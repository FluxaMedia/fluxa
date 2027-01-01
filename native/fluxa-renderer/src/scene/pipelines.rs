use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

#[derive(Clone)]
struct Recipe {
    device: wgpu::Device,
    layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    format: wgpu::TextureFormat,
}

impl Recipe {
    fn build(&self, features: u32) -> wgpu::RenderPipeline {
        super::specialised(&self.device, &self.layout, &self.shader, self.format, features)
    }
}

pub(super) struct Pipelines {
    recipe: Recipe,
    general: wgpu::RenderPipeline,
    ready: HashMap<u32, wgpu::RenderPipeline>,
    asked: HashSet<u32>,
    built: (Sender<(u32, wgpu::RenderPipeline)>, Receiver<(u32, wgpu::RenderPipeline)>),
    builders: Vec<JoinHandle<()>>,
}

impl Pipelines {
    pub(super) fn new(
        device: &wgpu::Device,
        layout: wgpu::PipelineLayout,
        shader: wgpu::ShaderModule,
        format: wgpu::TextureFormat,
    ) -> Self {
        let recipe = Recipe {
            device: device.clone(),
            layout,
            shader,
            format,
        };
        Self {
            general: recipe.build(u32::MAX),
            recipe,
            ready: HashMap::new(),
            asked: HashSet::new(),
            built: channel(),
            builders: Vec::new(),
        }
    }

    pub(super) fn request(&mut self, features: impl Iterator<Item = u32>) {
        self.ready.extend(self.built.1.try_iter());
        let missing: Vec<_> = features.filter(|features| self.asked.insert(*features)).collect();
        if missing.is_empty() {
            return;
        }
        let recipe = self.recipe.clone();
        let done = self.built.0.clone();
        let build = move || {
            for features in missing {
                if done.send((features, recipe.build(features))).is_err() {
                    break;
                }
            }
        };
        #[cfg(target_arch = "wasm32")]
        {
            build();
            self.ready.extend(self.built.1.try_iter());
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.builders.retain(|builder| !builder.is_finished());
            let spawned = std::thread::Builder::new().name("fluxa-shaders".into()).spawn(build);
            self.builders.extend(spawned.ok());
        }
    }

    pub(super) fn get(&self, features: u32) -> &wgpu::RenderPipeline {
        self.ready.get(&features).unwrap_or(&self.general)
    }

    #[cfg(all(test, feature = "desktop-demo"))]
    pub(super) fn settle(&mut self) {
        while self.ready.len() < self.asked.len() {
            self.ready.extend(self.built.1.recv());
        }
    }
}

impl Drop for Pipelines {
    fn drop(&mut self) {
        drop(std::mem::replace(&mut self.built, channel()));
        for builder in self.builders.drain(..) {
            let _ = builder.join();
        }
    }
}
