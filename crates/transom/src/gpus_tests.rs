use std::os::unix::fs::symlink;

use super::*;

/// A copy of how a system with two graphics cards describes them. The monitor
/// is connected to the first one, and the firmware used the second one.
struct System(PathBuf);

impl System {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("transom-gpus-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let system = Self(root);
        system.add(
            0,
            128,
            "0",
            &[("DP-1", "connected"), ("HDMI-A-1", "disconnected")],
        );
        system.add(1, 129, "1", &[("DP-2", "disconnected")]);
        system
    }

    fn add(&self, card: u32, render: u32, first: &str, connectors: &[(&str, &str)]) {
        let (card, render) = (format!("card{card}"), format!("renderD{render}"));
        let write = |path: PathBuf, text: &str| {
            let directory = path.parent().expect("the file is in a directory");
            fs::create_dir_all(directory).expect("the directory can be created");
            fs::write(path, text).expect("the file can be written");
        };
        let description = self.0.join("sys").join(&card);
        write(description.join("device/boot_vga"), &format!("{first}\n"));
        write(description.join("device/drm").join(&render).join("dev"), "");
        for (connector, status) in connectors {
            let connector = description.join(format!("{card}-{connector}/status"));
            write(connector, &format!("{status}\n"));
        }
        for file in [&card, &render] {
            write(self.0.join("dev").join(file), "");
            let link = self.0.join("dev").join(format!("by-path-{file}"));
            symlink(file, link).expect("the link can be created");
        }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join("dev").join(name)
    }

    fn chosen(&self, render: Option<&str>, ignored: &[&str]) -> Option<PathBuf> {
        let cards = ["card0", "card1"].map(|name| self.file(name));
        let gpus = cards.map(|card| Gpu::describe(card, &self.0.join("sys")));
        let settings = Settings {
            render: render.map(|name| self.file(name)),
            ignored: ignored.iter().map(|name| self.file(name)).collect(),
        };
        choose(gpus.into_iter().flatten().collect(), &settings).map(|gpu| gpu.card)
    }
}

impl Drop for System {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_card_with_a_monitor_is_used_without_settings() {
    let system = System::new("usual");
    assert_eq!(system.chosen(None, &[]), Some(system.file("card0")));
}

#[test]
fn the_card_of_the_firmware_is_used_when_no_monitor_is_connected() {
    let system = System::new("dark");
    let status = system.0.join("sys/card0/card0-DP-1/status");
    fs::write(status, "disconnected\n").expect("the file can be written");
    assert_eq!(system.chosen(None, &[]), Some(system.file("card1")));
}

#[test]
fn a_card_can_be_wanted_by_any_of_its_files() {
    let system = System::new("wanted");
    for name in ["card1", "renderD129", "by-path-card1", "by-path-renderD129"] {
        assert_eq!(system.chosen(Some(name), &[]), Some(system.file("card1")));
    }
}

#[test]
fn an_ignored_card_is_never_used() {
    let system = System::new("ignored");
    for name in ["card0", "renderD128", "by-path-card0", "by-path-renderD128"] {
        let chosen = system.chosen(Some("card0"), &[name]);
        assert_eq!(chosen, Some(system.file("card1")), "{name}");
    }
    assert_eq!(system.chosen(None, &["card0", "card1"]), None);
}

#[test]
fn a_wanted_card_that_is_gone_does_not_prevent_the_start() {
    let system = System::new("gone");
    let chosen = system.chosen(Some("card7"), &["card8"]);
    assert_eq!(chosen, Some(system.file("card0")));
}
