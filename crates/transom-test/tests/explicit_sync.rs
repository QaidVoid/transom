//! Clients that say themselves when their buffers are finished. All of this needs
//! a GPU, so it is not checked on a machine without one.

use std::{
    fs::{self, File},
    os::fd::OwnedFd,
    sync::{Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use smithay::{
    backend::{
        allocator::{
            Allocator, Buffer, Fourcc, Modifier,
            dmabuf::{AsDmabuf, Dmabuf},
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        drm::DrmDeviceFd,
        renderer::{Bind, Color32F, Frame, Renderer, gles::GlesRenderer, sync::SyncPoint},
    },
    reexports::drm::control::{Device as _, syncobj},
    utils::{DeviceFd, Rectangle, Transform},
};
use transom_config::Config;
use transom_core::Settings;
use transom_test::{
    ClientId, Device, GpuBuffer, GpuMemory, Harness, Timeline, VirtualOutput, Window,
};

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 256,
    height: 128,
    scale: 1.0,
    refresh: 60_000,
};
const SIZE: (i32, i32) = (128, 128);

const RED: [f32; 3] = [1.0, 0.0, 0.0];
const GREEN: [f32; 3] = [0.0, 1.0, 0.0];
const BLUE: [f32; 3] = [0.0, 0.0, 1.0];
/// Nobody may ever see this.
const JUNK: [f32; 3] = [1.0, 1.0, 1.0];

/// The tests share the GPU and the open files of the process.
static TURN: Mutex<()> = Mutex::new(());

/// A program that draws with the GPU.
struct Artist {
    device: Device,
    card: DrmDeviceFd,
    renderer: GlesRenderer,
    allocator: GbmAllocator<File>,
}

/// Points in time that the GPU or a program reaches.
struct Points {
    card: DrmDeviceFd,
    handle: syncobj::Handle,
}

impl Artist {
    /// Uses the first GPU that can share memory and whose compositor offers what
    /// is tested here.
    fn find() -> Option<Self> {
        let gpus = Device::gpus().unwrap_or_default().into_iter();
        let mut usable = gpus.filter_map(|(path, device)| {
            let open = || File::options().read(true).write(true).open(&path).ok();
            let card = DrmDeviceFd::new(DeviceFd::from(OwnedFd::from(open()?)));
            let memory = GbmDevice::new(open()?).ok()?;
            let mut artist = Self {
                renderer: transom::gl::renderer(&device).ok()?,
                allocator: GbmAllocator::new(memory, GbmBufferFlags::RENDERING),
                device,
                card,
            };
            artist.canvas()?;
            let mut harness = Harness::on_device(OUTPUT, &artist.device);
            let client = harness.connect();
            harness[client].can_sync().then_some(artist)
        });
        let artist = usable.next();
        if artist.is_none() {
            eprintln!("NOT CHECKED: this machine has no GPU with explicit sync");
        }
        artist
    }

    fn canvas(&mut self) -> Option<Dmabuf> {
        let (width, height) = (SIZE.0 as u32, SIZE.1 as u32);
        let modifiers = [Modifier::Linear];
        let buffer = self
            .allocator
            .create_buffer(width, height, Fourcc::Argb8888, &modifiers);
        buffer.ok()?.export().ok()
    }

    /// Lets the GPU draw junk for a while and one color at the end.
    fn draw(&mut self, canvas: &mut Dmabuf, [red, green, blue]: [f32; 3], work: u32) -> SyncPoint {
        let mut target = self.renderer.bind(canvas).expect("it can be drawn to");
        let mut frame = self
            .renderer
            .render(&mut target, SIZE.into(), Transform::Normal)
            .expect("a frame can be drawn");
        let all = [Rectangle::from_size(SIZE.into())];
        let [junk_red, junk_green, junk_blue] = JUNK;
        for _ in 0..work {
            let junk = Color32F::new(junk_red, junk_green, junk_blue, 1.0);
            frame.clear(junk, &all).expect("it can be cleared");
        }
        let color = Color32F::new(red, green, blue, 1.0);
        frame.clear(color, &all).expect("it can be cleared");
        frame.finish().expect("the frame can be finished")
    }

    fn points(&self) -> Points {
        let handle = self.card.create_syncobj(false);
        Points {
            card: self.card.clone(),
            handle: handle.expect("the GPU has timelines"),
        }
    }

    fn harness(&self) -> Harness {
        let mut harness = Harness::on_device(OUTPUT, &self.device);
        harness.configure(&Config {
            settings: Settings::default(),
            border: 0,
            ..Config::default()
        });
        harness
    }
}

impl Points {
    fn share(&self) -> OwnedFd {
        let shared = self.card.syncobj_to_fd(self.handle, false);
        shared.expect("a timeline can be shared")
    }

    fn reach(&self, point: u64) {
        let result = self.card.syncobj_timeline_signal(&[self.handle], &[point]);
        result.expect("a point can be signaled");
    }

    fn is_reached(&self, point: u64) -> bool {
        let mut points = [0];
        let result = self
            .card
            .syncobj_timeline_query(&[self.handle], &mut points, false);
        result.expect("a timeline can be read");
        points[0] >= point
    }
}

fn memory(canvas: &Dmabuf) -> GpuMemory {
    let planes = canvas.handles().zip(canvas.offsets().zip(canvas.strides()));
    GpuMemory {
        width: SIZE.0,
        height: SIZE.1,
        format: canvas.format().code as u32,
        modifier: canvas.format().modifier.into(),
        planes: planes
            .map(|(plane, (offset, stride))| {
                let plane = plane.try_clone_to_owned();
                (plane.expect("the memory can be shared"), offset, stride)
            })
            .collect(),
    }
}

/// A window whose client says when its buffers are finished.
struct Painter {
    client: ClientId,
    window: Window,
    /// The client signals these when a buffer is finished.
    ready: Points,
    /// The compositor signals these when a buffer is free.
    free: Points,
    timelines: (Timeline, Timeline),
}

impl Painter {
    fn new(harness: &mut Harness, artist: &Artist) -> Self {
        let (ready, free) = (artist.points(), artist.points());
        let client = harness.connect();
        let window = harness[client].open_window();
        let timelines = (
            harness[client].import_timeline(&ready.share()),
            harness[client].import_timeline(&free.share()),
        );
        harness.settle();
        harness[client].acknowledge(window);
        Self {
            client,
            window,
            ready,
            free,
            timelines,
        }
    }

    fn share(&self, harness: &mut Harness, canvas: &Dmabuf) -> GpuBuffer {
        let buffer = harness[self.client].share(&memory(canvas));
        harness.settle();
        assert_eq!(harness[self.client].is_accepted(buffer), Some(true));
        buffer
    }

    /// Shows a buffer that is finished and free at the same point of both
    /// timelines.
    fn show(&self, harness: &mut Harness, buffer: GpuBuffer, point: u64) {
        let (ready, free) = self.timelines;
        harness[self.client].show_synced(self.window, buffer, (ready, point), (free, point));
        harness.settle();
    }
}

fn wait_until(harness: &mut Harness, what: &str, mut is_done: impl FnMut(&mut Harness) -> bool) {
    let start = Instant::now();
    while !is_done(harness) {
        assert!(start.elapsed() < Duration::from_secs(10), "no {what}");
        thread::sleep(Duration::from_millis(1));
        harness.advance(Duration::from_millis(16));
    }
}

/// Whether a color can be seen anywhere.
fn shows(harness: &mut Harness, color: [f32; 3]) -> bool {
    let [red, green, blue] = color.map(|part| (part * 255.0) as u8);
    let picture = harness.picture();
    let mut places = (0..256).step_by(8);
    places.any(|x| picture.pixel(x, 64) == [red, green, blue, 255])
}

fn files() -> usize {
    let files = fs::read_dir("/proc/self/fd").expect("the system tells it");
    files.count()
}

fn wait_for_turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

#[test]
fn a_buffer_that_is_never_finished_stops_only_its_own_window() {
    let _turn = wait_for_turn();
    let Some(mut artist) = Artist::find() else {
        return;
    };
    let mut harness = artist.harness();
    let slow = Painter::new(&mut harness, &artist);
    let quick = Painter::new(&mut harness, &artist);
    let mut buffers = Vec::new();
    for (painter, color) in [(&slow, RED), (&slow, BLUE), (&quick, GREEN), (&quick, RED)] {
        let mut canvas = artist.canvas().expect("there is memory");
        let _finished = artist.draw(&mut canvas, color, 0).wait();
        buffers.push(painter.share(&mut harness, &canvas));
    }
    for (painter, buffer) in [(&slow, buffers[0]), (&quick, buffers[2])] {
        painter.ready.reach(1);
        painter.show(&mut harness, buffer, 1);
    }
    wait_until(&mut harness, "first pictures", |harness| {
        shows(harness, RED) && shows(harness, GREEN)
    });

    slow.show(&mut harness, buffers[1], 2);
    quick.ready.reach(2);
    quick.show(&mut harness, buffers[3], 2);
    wait_until(&mut harness, "change of the other window", |harness| {
        !shows(harness, GREEN) && quick.free.is_reached(1)
    });
    harness.advance(Duration::from_secs(5));
    assert!(shows(&mut harness, RED));
    assert!(!shows(&mut harness, BLUE));
    assert!(!slow.free.is_reached(1), "the buffer is still shown");

    slow.ready.reach(2);
    wait_until(&mut harness, "late picture", |harness| {
        shows(harness, BLUE) && slow.free.is_reached(1)
    });
    assert!(!slow.free.is_reached(2));
}

/// The client says that its buffer is finished while the GPU still draws into it.
/// The GPU itself lets the compositor wait then, so a frame that reads the buffer
/// takes at least as long.
#[test]
fn a_buffer_is_not_free_while_a_frame_reads_it() {
    let _turn = wait_for_turn();
    let Some(mut artist) = Artist::find() else {
        return;
    };
    let mut harness = artist.harness();
    let painter = Painter::new(&mut harness, &artist);
    let mut canvases = [(); 2].map(|()| artist.canvas().expect("there is memory"));
    for (canvas, color) in canvases.iter_mut().zip([RED, GREEN]) {
        let _finished = artist.draw(canvas, color, 0).wait();
    }
    let buffers = [0, 1].map(|index| painter.share(&mut harness, &canvases[index]));
    painter.ready.reach(100);
    painter.show(&mut harness, buffers[1], 1);
    wait_until(&mut harness, "first picture", |harness| {
        shows(harness, GREEN)
    });

    let mut checked = 0;
    for turn in 1..=5 {
        let point = 2 * turn;
        let drawing = artist.draw(&mut canvases[0], RED, 20_000);
        painter.show(&mut harness, buffers[0], point);
        harness.advance(Duration::from_millis(17));
        painter.show(&mut harness, buffers[1], point + 1);
        let is_free = painter.free.is_reached(point);
        if !drawing.is_reached() {
            assert!(!is_free, "the frame cannot be finished yet");
            checked += 1;
        }
        let _finished = drawing.wait();
        wait_until(&mut harness, "free buffer", |_| {
            painter.free.is_reached(point)
        });
    }
    assert!(checked > 0, "the GPU was never busy");
}

#[test]
fn a_client_that_reuses_its_buffers_at_once_never_shows_unfinished_ones() {
    let _turn = wait_for_turn();
    let Some(mut artist) = Artist::find() else {
        return;
    };
    let mut harness = artist.harness();
    let painter = Painter::new(&mut harness, &artist);
    let mut canvases = [(); 2].map(|()| artist.canvas().expect("there is memory"));
    let buffers = [0, 1].map(|index| painter.share(&mut harness, &canvases[index]));
    for turn in 0..120 {
        let (index, color) = (turn % 2, [RED, GREEN, BLUE][turn % 3]);
        let point = turn as u64 + 1;
        if turn >= 2 {
            wait_until(&mut harness, "free buffer", |_| {
                painter.free.is_reached(point - 2)
            });
        }
        let finished = artist.draw(&mut canvases[index], color, 200);
        painter.show(&mut harness, buffers[index], point);
        assert!(!shows(&mut harness, JUNK), "junk in turn {turn}");
        let _finished = finished.wait();
        painter.ready.reach(point);
        wait_until(&mut harness, "new picture", |harness| shows(harness, color));
    }
}

#[test]
fn an_output_that_goes_away_keeps_no_buffer_and_stops_no_window() {
    let _turn = wait_for_turn();
    let Some(mut artist) = Artist::find() else {
        return;
    };
    let mut harness = artist.harness();
    let first = harness.first_output();
    let painter = Painter::new(&mut harness, &artist);
    let mut canvases = [(); 2].map(|()| artist.canvas().expect("there is memory"));
    let _finished = artist.draw(&mut canvases[1], BLUE, 0).wait();
    let buffers = [0, 1].map(|index| painter.share(&mut harness, &canvases[index]));

    let drawing = artist.draw(&mut canvases[0], RED, 20_000);
    painter.ready.reach(1);
    painter.show(&mut harness, buffers[0], 1);
    harness.advance(Duration::from_millis(17));
    painter.show(&mut harness, buffers[1], 2);
    let position = (OUTPUT.width.into(), 0);
    let second = harness.add_output(VirtualOutput { position, ..OUTPUT });
    harness.remove_output(first);
    harness.settle();
    let _finished = drawing.wait();
    assert!(
        !painter.free.is_reached(1),
        "it is still the newest picture"
    );

    painter.ready.reach(2);
    wait_until(&mut harness, "picture on the other output", |harness| {
        harness.advance(Duration::from_millis(17));
        let [red, green, blue] = BLUE.map(|part| (part * 255.0) as u8);
        let is_shown = harness.visible(second).pixel(64, 64) == [red, green, blue, 255];
        is_shown && painter.free.is_reached(1)
    });
}

#[test]
fn a_client_that_leaves_takes_its_unfinished_buffers_along() {
    let _turn = wait_for_turn();
    let Some(mut artist) = Artist::find() else {
        return;
    };
    let mut harness = artist.harness();
    let canvas = artist.canvas().expect("there is memory");
    let leave = |harness: &mut Harness| {
        let painter = Painter::new(harness, &artist);
        let buffer = painter.share(harness, &canvas);
        for point in 1..=50 {
            painter.show(harness, buffer, point);
        }
        harness[painter.client].destroy(painter.window);
        harness.advance(Duration::from_secs(1));
        files()
    };
    let before = leave(&mut harness);
    let after = leave(&mut harness);
    assert!(after < before + 50, "{before} files became {after}");
}

#[test]
fn a_client_with_too_many_unfinished_buffers_is_disconnected() {
    let _turn = wait_for_turn();
    let Some(mut artist) = Artist::find() else {
        return;
    };
    let mut harness = artist.harness();
    let canvas = artist.canvas().expect("there is memory");
    let painter = Painter::new(&mut harness, &artist);
    let other = harness.connect();
    harness[painter.client].expect_to_be_lost();
    let buffer = painter.share(&mut harness, &canvas);
    for point in 1..3000 {
        if harness[painter.client].is_lost() {
            break;
        }
        painter.show(&mut harness, buffer, point);
    }
    assert!(harness[painter.client].is_lost());
    assert!(!harness[other].is_lost());
}
