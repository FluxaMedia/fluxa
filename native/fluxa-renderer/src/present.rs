use std::sync::OnceLock;

pub type Partial<'a> = (&'a [[u32; 4]], wgpu::LoadOpDontCare);

#[derive(Default)]
pub struct Presentation {
    pipeline: OnceLock<wgpu::RenderPipeline>,
}

impl Presentation {
    pub fn encode(
        &self,
        device: &wgpu::Device,
        source: &wgpu::Texture,
        target: &wgpu::Texture,
        partial: Option<Partial>,
    ) -> wgpu::CommandBuffer {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("fluxa-scene-present"),
        });
        if partial.is_none() && target.usage().contains(wgpu::TextureUsages::COPY_DST) {
            encoder.copy_texture_to_texture(
                source.as_image_copy(),
                target.as_image_copy(),
                source.size(),
            );
        } else {
            self.draw(device, &mut encoder, source, target, partial);
        }
        encoder.finish()
    }

    fn draw(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::Texture,
        target: &wgpu::Texture,
        partial: Option<Partial>,
    ) {
        let format = target.format().remove_srgb_suffix();
        let pipeline = self.pipeline.get_or_init(|| pipeline(device, format));
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fluxa-present"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(
                    &source.create_view(&Default::default()),
                ),
            }],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor {
            format: Some(format),
            ..Default::default()
        });
        let load = match partial {
            Some((_, keep)) => wgpu::LoadOp::DontCare(keep),
            None => wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("fluxa-present"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind, &[]);
        let Some((rects, _)) = partial else {
            pass.draw(0..3, 0..1);
            return;
        };
        for &[x, y, width, height] in rects {
            let y = match flipped() {
                true => target.height().saturating_sub(y + height),
                false => y,
            };
            pass.set_scissor_rect(x, y, width, height);
            pass.draw(0..3, 0..1);
        }
    }
}

fn flipped() -> bool {
    std::env::var_os("WGPU_GL_DIRECT_PRESENT").is_some()
}

fn pipeline(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::include_wgsl!("present.wgsl"));
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("fluxa-present"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vertex"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fragment"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("flipped", f64::from(u8::from(flipped())))],
                ..Default::default()
            },
            targets: &[Some(format.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}
