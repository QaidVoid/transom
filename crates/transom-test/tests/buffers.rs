//! What happens with buffers that clients share from a GPU.

use std::{
    fs::File,
    os::fd::OwnedFd,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
use smithay::{
    backend::{
        allocator::{
            Allocator, Buffer, Fourcc, Modifier,
            dmabuf::{AsDmabuf, Dmabuf},
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        renderer::{Bind, Color32F, ExportMem, Frame, Renderer, gles::GlesRenderer},
    },
    utils::{Rectangle, Transform},
};
use transom_config::Config;
use transom_core::LayoutKind;
use transom_core::Settings;
use transom_test::{
    Device, GpuMemory, Harness, MemoryOffer, Recorded, ShotAnswer, Subject, VirtualOutput,
};

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 64,
    height: 48,
    scale: 1.0,
    refresh: 60_000,
};
const SIZE: (i32, i32) = (64, 48);

/// Memory that no GPU knows.
fn ordinary_memory() -> OwnedFd {
    let memory = memfd_create("transom-test", MemfdFlags::CLOEXEC).expect("there is memory");
    ftruncate(&memory, 256 * 48).expect("it can grow");
    memory
}

#[test]
fn a_renderer_without_a_gpu_offers_no_gpu_buffers() {
    let mut harness = Harness::new(OUTPUT);
    let client = harness.connect();
    assert!(!harness[client].can_share());
}

/// Memory of the GPU behind `node`. Returns nothing when the GPU cannot give
/// memory to other programs.
fn allocate(node: &Path, format: Fourcc) -> Option<Dmabuf> {
    let file = File::options().read(true).write(true).open(node);
    let device = GbmDevice::new(file.ok()?).ok()?;
    let mut allocator = GbmAllocator::new(device, GbmBufferFlags::RENDERING);
    let (width, height) = (64, 48);
    let memory = allocator.create_buffer(width, height, format, &[Modifier::Linear]);
    memory.ok()?.export().ok()
}

/// What a client says about its memory.
fn described(memory: &Dmabuf) -> GpuMemory {
    let planes = memory.handles().zip(memory.offsets().zip(memory.strides()));
    GpuMemory {
        width: SIZE.0,
        height: SIZE.1,
        format: memory.format().code as u32,
        modifier: memory.format().modifier.into(),
        planes: planes
            .map(|(plane, (offset, stride))| {
                let plane = plane.try_clone_to_owned();
                (plane.expect("the memory can be shared"), offset, stride)
            })
            .collect(),
    }
}

/// Allocates memory on the GPU behind `node`, and lets the GPU draw into it
/// for a while. It ends up blue on the left and green on the right. Returns
/// nothing when the GPU cannot give memory to other programs.
fn draw_on_gpu(node: &Path, renderer: &mut GlesRenderer) -> Option<Dmabuf> {
    let mut memory = allocate(node, Fourcc::Argb8888)?;
    let mut target = renderer.bind(&mut memory).expect("it can be drawn to");
    let mut frame = renderer
        .render(&mut target, SIZE.into(), Transform::Normal)
        .expect("a frame can be drawn");
    let all = Rectangle::from_size(SIZE.into());
    let right = Rectangle::new((32, 0).into(), (32, 48).into());
    for _ in 0..500 {
        frame
            .clear(Color32F::new(1.0, 0.0, 0.0, 1.0), &[all])
            .expect("it can be cleared");
    }
    for (color, area) in [([0.0, 0.0, 1.0, 1.0], all), ([0.0, 1.0, 0.0, 1.0], right)] {
        frame
            .clear(color.into(), &[area])
            .expect("it can be cleared");
    }
    let _still_drawing = frame.finish().expect("the frame can be finished");
    drop(target);
    Some(memory)
}

#[test]
fn a_gpu_buffer_shows_what_the_gpu_drew_and_a_wrong_one_is_refused() {
    let gpus = Device::gpus().unwrap_or_default().into_iter();
    let mut usable = gpus.filter_map(|(node, device)| {
        let mut renderer = transom::gl::renderer(&device).ok()?;
        let memory = draw_on_gpu(&node, &mut renderer)?;
        Some((node, device, renderer, memory))
    });
    let Some((node, device, _renderer, memory)) = usable.next() else {
        eprintln!("NOT CHECKED: this machine has no GPU that Mesa can use");
        return;
    };
    let memory = described(&memory);

    let mut harness = Harness::on_device(OUTPUT, &device);
    harness.configure(&Config {
        settings: Settings::default(),
        border: 0,
        ..Config::default()
    });
    let client = harness.connect();
    let window = harness[client].open_window();
    let buffer = harness[client].share(&memory);
    let wrong = harness[client].share(&GpuMemory {
        planes: vec![(ordinary_memory(), 0, 256)],
        ..memory
    });
    harness.settle();
    assert_eq!(harness[client].is_accepted(wrong), Some(false));
    assert_eq!(harness[client].is_accepted(buffer), Some(true));
    harness[client].acknowledge(window);
    harness[client].show(window, buffer);

    let start = Instant::now();
    while harness.picture().pixel(5, 5) == [0, 0, 0, 255] {
        assert!(start.elapsed() < Duration::from_secs(10), "nothing came");
        thread::sleep(Duration::from_millis(1));
    }
    let picture = harness.picture();
    for (x, y) in [(0, 0), (31, 47), (32, 0), (63, 47)] {
        let color = if x < 32 {
            [0, 0, 255, 255]
        } else {
            [0, 255, 0, 255]
        };
        assert_eq!(
            picture.pixel(x, y),
            color,
            "({x}, {y}) on {}",
            node.display()
        );
    }
}

#[test]
fn a_program_gets_a_picture_of_an_output_in_memory_of_the_gpu() {
    let gpus = Device::gpus().unwrap_or_default().into_iter();
    let mut usable = gpus.filter_map(|(node, device)| {
        let renderer = transom::gl::renderer(&device).ok()?;
        Some((allocate(&node, Fourcc::Xrgb8888)?, device, renderer))
    });
    let Some((mut memory, device, mut renderer)) = usable.next() else {
        eprintln!("NOT CHECKED: this machine has no GPU that Mesa can use");
        return;
    };
    let mut harness = Harness::on_device(OUTPUT, &device);
    harness.configure(&Config {
        settings: Settings::default(),
        border: 0,
        ..Config::default()
    });
    let client = harness.connect();
    let window = harness[client].open_window();
    harness.settle();
    harness[client].acknowledge(window);
    harness[client].draw(window, 32, 48, [255, 0, 0]);
    harness.show();

    let viewer = harness.connect();
    let buffer = harness[viewer].share(&described(&memory));
    let shot = harness[viewer].take_shot(0, None, false);
    harness.settle();
    harness[viewer].copy_shot_to_gpu(shot, buffer);
    harness.settle();
    let answer = harness[viewer].shot_answer(shot);
    assert_eq!(answer, Some(&ShotAnswer::Ready(Vec::new())));
    assert_shows_output(&mut harness, &mut renderer, &mut memory);

    harness[client].draw(window, 32, 48, [0, 0, 255]);
    harness.show();
    let recording = harness[viewer].record(Subject::Output(0), false);
    harness.settle();
    let terms = harness[viewer].recording_terms(recording);
    let layout = (Fourcc::Xrgb8888 as u32, described(&memory).modifier);
    assert!(terms.is_some_and(|terms| terms.gpu.contains(&layout)));
    harness[viewer].record_to_gpu(recording, buffer);
    harness.settle();
    let answer = harness[viewer].recorded(recording);
    assert!(matches!(answer, Some(Recorded::Ready { .. })), "{answer:?}");
    assert_shows_output(&mut harness, &mut renderer, &mut memory);
}

/// Compares memory of the GPU with what the output shows, which is not black.
fn assert_shows_output(harness: &mut Harness, renderer: &mut GlesRenderer, memory: &mut Dmabuf) {
    let target = renderer.bind(memory).expect("it can be read");
    let all = Rectangle::from_size(SIZE.into());
    let mapping = renderer.copy_framebuffer(&target, all, Fourcc::Abgr8888);
    let mapping = mapping.expect("it can be copied");
    let pixels = renderer.map_texture(&mapping).expect("it can be read");
    let pixels = pixels.as_chunks::<4>().0;
    let right = harness.picture();
    for (index, pixel) in pixels.iter().enumerate() {
        let (x, y) = (index % 64, index / 64);
        assert_eq!(pixel[..3], right.pixel(x, y)[..3], "({x}, {y})");
    }
    assert!(pixels.iter().any(|pixel| pixel[..3] != [0, 0, 0]));
}

/// Whether an offer has a kind of memory that every GPU can write to, so that
/// programs on another one than ours can be shown.
fn has_common_memory(offer: &MemoryOffer) -> bool {
    let linear = u64::from(Modifier::Linear);
    let wanted = [Fourcc::Xrgb8888, Fourcc::Argb8888].map(|format| (format as u32, linear));
    wanted.iter().all(|kind| offer.formats.contains(kind))
}

#[test]
fn a_window_that_fills_a_display_learns_which_memory_that_reads() {
    let gpus = Device::gpus().unwrap_or_default().into_iter();
    let mut usable = gpus.filter(|(_, device)| transom::gl::renderer(device).is_ok());
    let Some((_, device)) = usable.next() else {
        eprintln!("NOT CHECKED: this machine has no GPU that Mesa can use");
        return;
    };
    let mut harness = Harness::on_device(OUTPUT, &device);
    harness.take_pictures(harness.first_output(), 0);
    harness.configure(&Config {
        settings: Settings {
            layout: LayoutKind::Tile,
            ..Settings::default()
        },
        border: 0,
        ..Config::default()
    });
    let client = harness.connect();
    let window = harness[client].open_window();
    harness[client].ask_for_memory(window);
    harness.settle();
    let usual = harness[client].memory_offers(window).to_vec();
    assert!(usual.iter().all(|offer| !offer.is_direct));
    assert!(usual.iter().any(has_common_memory), "{usual:?}");

    harness[client].acknowledge(window);
    harness[client].draw(window, 64, 48, [255, 0, 0]);
    harness.show();
    let offers = harness[client].memory_offers(window);
    let linear = u64::from(Modifier::Linear);
    assert!(offers[0].is_direct && !offers[0].formats.is_empty());
    assert!(
        offers[0]
            .formats
            .iter()
            .all(|(_, layout)| *layout == linear)
    );
    assert_eq!(offers[1..], usual);

    let other = harness[client].open_window();
    harness.settle();
    harness[client].acknowledge(other);
    harness[client].draw(other, 32, 48, [0, 255, 0]);
    harness.settle();
    harness[client].acknowledge(window);
    harness[client].draw(window, 32, 48, [255, 0, 0]);
    harness.show();
    assert_eq!(harness[client].memory_offers(window), usual);
}
