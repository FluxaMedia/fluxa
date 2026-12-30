use super::*;

fn subject_image(left: u32) -> RgbaImage {
    let mut image = RgbaImage::from_pixel(384, 216, image::Rgba([32, 40, 48, 255]));
    for y in 40..170 {
        for x in left..left + 70 {
            let shade = if (x / 3 + y / 3) % 2 == 0 { 235 } else { 90 };
            image.put_pixel(x, y, image::Rgba([shade, 150, 120, 255]));
        }
    }
    image
}

#[test]
fn subject_on_the_right_pulls_the_crop_right() {
    let profile = column_profile(&subject_image(290));
    assert!(framing_center(&profile, 0.4) > 0.6);
}

#[test]
fn subject_on_the_left_pulls_the_crop_left() {
    let profile = column_profile(&subject_image(20));
    assert!(framing_center(&profile, 0.4) < 0.4);
}

#[test]
fn centered_subject_stays_centered() {
    let profile = column_profile(&subject_image(157));
    assert_eq!(framing_center(&profile, 0.4), 0.5);
}

fn face(left: f32, right: f32) -> crate::faces::Face {
    crate::faces::Face { left, right }
}

#[test]
fn crop_holds_the_faces_that_fit_together() {
    let near = [face(0.1, 0.2), face(0.3, 0.4), face(0.8, 0.9)];
    let center = crate::faces::center_on(&near, 0.36).unwrap();
    assert!((center - 0.25).abs() < 1e-4);
}

#[test]
fn larger_face_wins_when_two_are_far_apart() {
    let center = crate::faces::center_on(&[face(0.1, 0.2), face(0.7, 0.9)], 0.36).unwrap();
    assert!((center - 0.8).abs() < 1e-4);
}

#[test]
fn face_wider_than_the_crop_is_still_centered() {
    let center = crate::faces::center_on(&[face(0.3, 0.8)], 0.36).unwrap();
    assert!((center - 0.55).abs() < 1e-4);
}

#[test]
fn flat_artwork_has_no_faces() {
    assert!(crate::faces::scan(&subject_image(157)).is_empty());
}

#[test]
fn transparent_margins_are_cropped_to_content() {
    let mut image = RgbaImage::new(20, 10);
    for x in 4..12 {
        image.put_pixel(x, 3, image::Rgba([255, 255, 255, 255]));
    }
    trim_transparent_margins(&mut image);
    assert_eq!(image.dimensions(), (8, 1));
}

#[test]
fn artwork_targets_cap_at_1080p_without_changing_aspect_ratio() {
    assert_eq!(bounded_target([3840, 2160]), [1920, 1080]);
    assert_eq!(bounded_target([2160, 3840]), [608, 1080]);
    assert_eq!(bounded_target([640, 480]), [640, 480]);
    assert_eq!(bounded_target([0, 0]), [1, 1]);
}

#[test]
fn queued_visible_artwork_moves_ahead_of_background_prefetch() {
    let queued = [
        QueuedArtwork {
            key: "prefetch".to_owned(),
            source_url: String::new(),
            target_size: [1, 1],
            priority: Priority::Prefetch,
            sequence: 0,
            epoch: 0,
            animated: false,
        },
        QueuedArtwork {
            key: "visible-first".to_owned(),
            source_url: String::new(),
            target_size: [1, 1],
            priority: Priority::Visible,
            sequence: 1,
            epoch: 0,
            animated: false,
        },
        QueuedArtwork {
            key: "hero".to_owned(),
            source_url: String::new(),
            target_size: [1, 1],
            priority: Priority::Hero,
            sequence: 2,
            epoch: 0,
            animated: false,
        },
        QueuedArtwork {
            key: "visible-second".to_owned(),
            source_url: String::new(),
            target_size: [1, 1],
            priority: Priority::Visible,
            sequence: 3,
            epoch: 0,
            animated: false,
        },
        QueuedArtwork {
            key: "visible-motion".to_owned(),
            source_url: String::new(),
            target_size: [1, 1],
            priority: Priority::Visible,
            sequence: 4,
            epoch: 0,
            animated: true,
        },
    ];

    assert_eq!(next_queued_index(&queued), Some(2));
    assert_eq!(
        next_queued_index(&[
            queued[0].clone(),
            queued[1].clone(),
            queued[3].clone(),
            queued[4].clone(),
        ]),
        Some(3)
    );
}

#[test]
fn current_frame_artwork_starts_first_and_top_of_screen_leads() {
    let item = |key: &str, sequence, epoch| QueuedArtwork {
        key: key.to_owned(),
        source_url: String::new(),
        target_size: [1, 1],
        priority: Priority::Visible,
        sequence,
        epoch,
        animated: false,
    };
    assert_eq!(
        next_queued_index(&[item("scrolled-past", 1, 3), item("on-screen", 9, 4)]),
        Some(1)
    );
    assert_eq!(
        next_queued_index(&[item("lower-row", 9, 4), item("top-row", 5, 4)]),
        Some(1)
    );
}

#[test]
fn requests_over_the_worker_limit_stay_queued_and_upgrade_priority() {
    let mut fetcher = ArtworkFetcher::new(None, 1);
    for index in 0..MAX_IN_FLIGHT {
        fetcher.in_flight.insert(format!("active-{index}"));
    }

    let key = fetcher
        .request(
            Some("https://artwork.example/poster.jpg"),
            [320, 480],
            Priority::Prefetch,
        )
        .expect("valid request should be accepted");
    assert_eq!(fetcher.queued.len(), 1);
    assert_eq!(fetcher.queued[0].priority, Priority::Prefetch);

    assert_eq!(
        fetcher.request(
            Some("https://artwork.example/poster.jpg"),
            [320, 480],
            Priority::Visible,
        ),
        Some(key)
    );
    assert_eq!(fetcher.queued.len(), 1);
    assert_eq!(fetcher.queued[0].priority, Priority::Visible);
}

#[test]
fn disk_cache_evicts_oldest_rasters_until_under_budget() {
    let old = std::time::UNIX_EPOCH + Duration::from_secs(1);
    let recent = std::time::UNIX_EPOCH + Duration::from_secs(3);
    let newest = std::time::UNIX_EPOCH + Duration::from_secs(5);
    let candidates = eviction_candidates(
        vec![
            (PathBuf::from("old.raster"), 60, old),
            (PathBuf::from("recent.raster"), 30, recent),
            (PathBuf::from("newest.raster"), 40, newest),
        ],
        130,
        69,
    );

    assert_eq!(
        candidates,
        vec![PathBuf::from("old.raster"), PathBuf::from("recent.raster")]
    );
}

#[test]
fn non_tmdb_sources_keep_their_url_but_get_a_target_cache_key() {
    let url = "https://provider.example/poster.webp";
    assert_eq!(fetch_url(url, [320, 180]), url);
    assert_ne!(request_key(url, [320, 180]), request_key(url, [640, 360]));
}

#[test]
fn tmdb_source_uses_the_smallest_suitable_variant() {
    let url = "https://image.tmdb.org/t/p/original/poster.jpg";
    assert!(fetch_url(url, [320, 450]).contains("/t/p/w500/poster.jpg"));
    assert!(fetch_url(url, [1920, 1080]).contains("/t/p/original/poster.jpg"));
}

#[test]
fn resized_rgba_is_premultiplied_at_transparent_edges() {
    let mut image = RgbaImage::new(2, 1);
    image.put_pixel(0, 0, image::Rgba([255, 255, 255, 0]));
    image.put_pixel(1, 0, image::Rgba([255, 0, 0, 255]));

    let resized = resize_rgba_preserving_alpha(image, [1, 1]);
    let pixel = resized.get_pixel(0, 0);
    assert!(pixel[0] <= pixel[3]);
    assert!(pixel[1] <= pixel[3]);
    assert!(pixel[2] <= pixel[3]);
}

#[test]
fn cache_budget_keeps_update_space_free() {
    assert_eq!(budget(300, 200, 64, 128), 64);
    assert_eq!(budget(140, 20, 64, 128), 32);
    assert_eq!(budget(20, 0, 64, 128), 0);
}

#[test]
fn opaque_artwork_is_cached_compressed_and_reads_back() {
    let directory = std::env::temp_dir().join(format!("fluxa-opaque-{}", std::process::id()));
    let path = directory.join("poster.raster");
    let image = RgbaImage::from_pixel(64, 96, image::Rgba([40, 90, 160, 255]));
    write_raster_cache(&path, &image);
    assert!(std::fs::metadata(&path).unwrap().len() < image.as_raw().len() as u64 / 4);
    let read = read_raster_cache(&path).unwrap();
    assert_eq!(read.dimensions(), (64, 96));
    assert!(read.get_pixel(10, 10).0[2].abs_diff(160) <= 3);
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn freed_slot_goes_to_the_card_still_on_screen() {
    let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
    runtime.block_on(async {
        let gate = Gate::new(1);
        let ticket = |rank, seen| {
            let ticket = std::sync::Arc::new(Ticket::default());
            ticket.refresh(rank, seen, 0);
            ticket
        };
        let held = gate.acquire(&ticket(1, 1)).await;
        let order = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let tasks = [("scrolled-past", 1), ("on-screen", 9)].map(|(name, seen)| {
            let (gate, order, ticket) = (gate.clone(), order.clone(), ticket(1, seen));
            tokio::spawn(async move {
                let _permit = gate.acquire(&ticket).await;
                order.lock().unwrap().push(name);
            })
        });
        tokio::task::yield_now().await;
        drop(held);
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(*order.lock().unwrap(), ["on-screen", "scrolled-past"]);
    });
}

#[cfg(target_os = "linux")]
#[test]
fn system_webp_decode_scales_and_premultiplies() {
    let source = RgbaImage::from_pixel(64, 96, image::Rgba([200, 100, 40, 128]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    source
        .write_to(&mut bytes, image::ImageFormat::WebP)
        .unwrap();
    let image = crate::libwebp::decode(bytes.get_ref(), [32, 48]).unwrap();
    assert_eq!(image.dimensions(), (32, 48));
    let pixel = image.get_pixel(16, 24).0;
    assert!(
        pixel
            .iter()
            .zip([100, 50, 20, 128])
            .all(|(got, want)| got.abs_diff(want) <= 1),
        "{pixel:?}"
    );
}
