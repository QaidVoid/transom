//! Cursor themes, in the format that X11 brought and most toolkits read.

use std::{
    env, fs,
    fs::File,
    io,
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
    time::Duration,
};

use smithay::input::pointer::CursorIcon;

/// What every file of a cursor starts with.
const MAGIC: u32 = u32::from_le_bytes(*b"Xcur");

/// The kind of a part of a file that is a picture.
const PICTURE: u32 = 0xfffd_0002;

/// The most parts that a file is believed to have.
const MOST_PARTS: u32 = 4096;

/// The largest width and height of a picture.
const LARGEST: u32 = 1024;

/// The theme that is searched when all others lack a cursor.
const LAST_THEME: &str = "default";

/// The most themes that are searched for a cursor.
const MOST_THEMES: usize = 16;

/// A theme, and where to look for it.
#[derive(Debug, Clone)]
pub(crate) struct Theme {
    name: String,
    directories: Vec<PathBuf>,
}

/// A cursor in one size.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Design {
    /// Its pictures, at least one. Several of them follow each other.
    pub(crate) pictures: Vec<Picture>,
    /// How much larger than its pictures it should be drawn.
    pub(crate) stretch: f64,
}

/// A picture of a cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Picture {
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// The pixel that points.
    pub(crate) hotspot: (u32, u32),
    /// How long it is shown.
    pub(crate) delay: Duration,
    /// Blue, green, red and alpha of every pixel. The colors are multiplied by
    /// alpha.
    pub(crate) pixels: Vec<u8>,
}

/// The place of a picture in a file.
#[derive(Debug, Clone, Copy)]
struct Entry {
    size: u32,
    position: u32,
}

impl Theme {
    pub(crate) fn new(name: String, directories: Vec<PathBuf>) -> Self {
        Self { name, directories }
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// Loads a cursor for a size in logical pixels and a scale, from this theme
    /// or from one that it is based on. Returns nothing when none of them has
    /// it.
    ///
    /// On an output with another scale, the cursor has the size that it has at
    /// a scale of one, multiplied by the scale. A theme may lack a picture for
    /// that. The next larger one is then drawn smaller.
    pub(crate) fn load(&self, icon: CursorIcon, size: u16, scale: f64) -> Option<Design> {
        let file = File::open(self.find(icon)?).ok()?;
        read(&file, size, scale).ok().flatten()
    }

    fn find(&self, icon: CursorIcon) -> Option<PathBuf> {
        let names = std::iter::once(icon.name()).chain(icon.alt_names().iter().copied());
        let mut themes = vec![self.name.clone()];
        let mut next = 0;
        while let Some(theme) = themes.get(next).cloned() {
            next += 1;
            for name in names.clone() {
                let places = self.directories.iter();
                let mut places = places.map(|place| place.join(&theme).join("cursors").join(name));
                if let Some(path) = places.find(|path| path.is_file()) {
                    return Some(path);
                }
            }
            for place in &self.directories {
                let parents = parents(&place.join(&theme).join("index.theme"));
                let is_new = |parent: &String| !themes.contains(parent);
                let parents: Vec<_> = parents.into_iter().filter(is_new).collect();
                themes.extend(parents);
            }
            themes.truncate(MOST_THEMES);
            if next == themes.len() && !themes.iter().any(|theme| theme == LAST_THEME) {
                themes.push(LAST_THEME.to_owned());
            }
        }
        None
    }
}

/// The directories in which themes usually are.
pub(crate) fn usual_directories() -> Vec<PathBuf> {
    let home = env::var_os("HOME").map(PathBuf::from);
    if let Some(directories) = env::var_os("XCURSOR_PATH") {
        let in_home = |path: PathBuf| match (path.strip_prefix("~"), &home) {
            (Ok(rest), Some(home)) => home.join(rest),
            _ => path,
        };
        return env::split_paths(&directories).map(in_home).collect();
    }
    let data = env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let data = data.or_else(|| Some(home.as_ref()?.join(".local/share")));
    let shared = env::var_os("XDG_DATA_DIRS").unwrap_or("/usr/local/share:/usr/share".into());
    let mut directories = Vec::new();
    directories.extend(data.map(|data| data.join("icons")));
    directories.extend(home.map(|home| home.join(".icons")));
    directories.extend(env::split_paths(&shared).map(|data| data.join("icons")));
    directories.push("/usr/share/pixmaps".into());
    directories
}

/// The themes on which the theme with this description is based.
fn parents(description: &Path) -> Vec<String> {
    let text = match description.is_file() {
        true => fs::read_to_string(description).unwrap_or_default(),
        false => String::new(),
    };
    let mut lines = text.lines();
    let parents = lines.find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "Inherits").then_some(value)
    });
    let parents = parents.unwrap_or_default().split([',', ';']);
    let parents = parents.map(|parent| parent.trim().to_owned());
    parents.filter(|parent| !parent.is_empty()).collect()
}

/// Reads the pictures that fit a size and a scale. A file has every picture in
/// many sizes and can have several megabytes, so this leaves the others out.
fn read(file: &File, size: u16, scale: f64) -> io::Result<Option<Design>> {
    let entries = entries(file)?;
    let distance = |entry: &&Entry| {
        let distance = entry.size.abs_diff(size.into());
        (distance, u32::MAX - entry.size)
    };
    let Some(usual) = entries.iter().min_by_key(distance) else {
        return Ok(None);
    };
    let wanted = f64::from(usual.size) * scale;
    let sizes = entries.iter().map(|entry| entry.size);
    let larger = sizes.clone().filter(|size| f64::from(*size) >= wanted);
    let Some(chosen) = larger.min().or_else(|| sizes.max()) else {
        return Ok(None);
    };
    let chosen_entries = entries.iter().filter(|entry| entry.size == chosen);
    let pictures = chosen_entries.map(|entry| picture(file, *entry));
    Ok(Some(Design {
        pictures: pictures.collect::<io::Result<_>>()?,
        stretch: wanted / f64::from(chosen),
    }))
}

/// The places of all pictures of a file.
fn entries(file: &File) -> io::Result<Vec<Entry>> {
    let [magic, start, _, count] = numbers(file, 0)?;
    if magic != MAGIC || count > MOST_PARTS {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut entries = Vec::new();
    for index in 0..count {
        let place = u64::from(start) + u64::from(index) * 12;
        let [kind, size, position] = numbers(file, place)?;
        if kind == PICTURE && size > 0 {
            entries.push(Entry { size, position });
        }
    }
    Ok(entries)
}

fn picture(file: &File, entry: Entry) -> io::Result<Picture> {
    let start = u64::from(entry.position);
    let [header, kind, _, _, width, height, x, y, delay] = numbers(file, start)?;
    let sizes = 1..=LARGEST;
    if kind != PICTURE || !sizes.contains(&width) || !sizes.contains(&height) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut pixels = vec![0; (width * height * 4) as usize];
    file.read_exact_at(&mut pixels, start + u64::from(header))?;
    Ok(Picture {
        width,
        height,
        hotspot: (x.min(width), y.min(height)),
        delay: Duration::from_millis(delay.into()),
        pixels,
    })
}

/// Reads numbers that follow each other in a file.
fn numbers<const N: usize>(file: &File, position: u64) -> io::Result<[u32; N]> {
    let mut bytes = [[0; 4]; N];
    file.read_exact_at(bytes.as_flattened_mut(), position)?;
    Ok(bytes.map(u32::from_le_bytes))
}

/// The corners of the cursor that is always there, for a size of 24. The first
/// one points.
const ARROW: [(f64, f64); 7] = [
    (1.0, 1.0),
    (1.0, 18.0),
    (5.0, 14.4),
    (8.0, 21.2),
    (11.2, 19.8),
    (8.2, 13.2),
    (13.6, 13.0),
];

/// The width of the light line around the arrow.
const LINE: f64 = 1.3;

/// How many points of a pixel are looked at in each direction.
const POINTS: u32 = 4;

/// Draws a cursor that needs no theme.
pub(crate) fn arrow(size: u16, scale: f64) -> Design {
    let zoom = f64::from(size) * scale / 24.0;
    let side = (24.0 * zoom).ceil().clamp(1.0, f64::from(LARGEST));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "both numbers are small and not negative"
    )]
    let [side, tip] = [side, ARROW[0].0 * zoom].map(|number| number as u32);
    let mut pixels = Vec::with_capacity((side * side * 4) as usize);
    for (y, x) in (0..side).flat_map(|y| (0..side).map(move |x| (y, x))) {
        let (mut dark, mut light) = (0, 0);
        for point in 0..POINTS * POINTS {
            let place = |start: u32, step: u32| {
                (f64::from(start) + (f64::from(step) + 0.5) / f64::from(POINTS)) / zoom
            };
            let point = (place(x, point % POINTS), place(y, point / POINTS));
            match depth(point) {
                Some(depth) if depth > LINE => dark += 1,
                Some(_) => light += 1,
                None => {}
            }
        }
        let share = |points: u32| u8::try_from(points * 255 / (POINTS * POINTS)).unwrap_or(255);
        let gray = share(light).saturating_add(share(dark) / 9);
        pixels.extend_from_slice(&[gray, gray, gray, share(light + dark)]);
    }
    Design {
        pictures: vec![Picture {
            width: side,
            height: side,
            hotspot: (tip, tip),
            delay: Duration::ZERO,
            pixels,
        }],
        stretch: 1.0,
    }
}

/// How far a point lies from the outline of the arrow, if it is inside.
fn depth((x, y): (f64, f64)) -> Option<f64> {
    let mut is_inside = false;
    let mut nearest = f64::INFINITY;
    let ends = ARROW.iter().skip(1).chain(&ARROW[..1]);
    for (&(ax, ay), &(bx, by)) in ARROW.iter().zip(ends) {
        let (dx, dy) = (bx - ax, by - ay);
        is_inside ^= (ay > y) != (by > y) && x < ax + dx * (y - ay) / dy;
        let along = ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy);
        let along = along.clamp(0.0, 1.0);
        nearest = nearest.min((x - ax - along * dx).hypot(y - ay - along * dy));
    }
    is_inside.then_some(nearest)
}

#[cfg(test)]
#[path = "cursor_theme_tests.rs"]
mod tests;
