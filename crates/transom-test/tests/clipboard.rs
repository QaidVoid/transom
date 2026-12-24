//! Copying and pasting, also after a program has ended.

use std::{fs, path::Path, time::Duration};

use arbtest::arbitrary::{Result, Unstructured};
use transom_test::{Board, ClientId, Copied, Harness, VirtualOutput, Window, Written};

const LEFT: u32 = 0x110;

const TEXT: &str = "text/plain;charset=utf-8";
const PNG: &str = "image/png";
const SECRET: &str = "x-kde-passwordManagerHint";

const MEGABYTE: usize = 1024 * 1024;

/// How long a program may keep others waiting.
const PATIENCE: Duration = Duration::from_secs(6);

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 100,
    height: 60,
    scale: 1.0,
    refresh: 100_000,
};

fn harness(name: &str, settings: &str) -> Harness {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("clipboard-{name}.stav"));
    let text = format!("layout {{ usual = tile, tile {{ share = 0.5 }} }}\n{settings}\n");
    fs::write(&path, text).expect("the directory for tests can be written");
    let config = transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"));
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&config);
    harness
}

/// Opens a window of an application, which gets the focus.
fn open_window(harness: &mut Harness, client: ClientId, app_id: &str) -> Window {
    let window = harness[client].create_window();
    harness[client].set_app_id(window, app_id);
    harness[client].commit(window);
    harness.settle();
    harness[client].acknowledge(window);
    harness[client].draw(window, 40, 40, [255, 0, 0]);
    harness.show();
    window
}

/// A program with a window that has the focus now.
fn open(harness: &mut Harness) -> ClientId {
    let client = harness.connect();
    open_window(harness, client, "program");
    client
}

fn copy(harness: &mut Harness, client: ClientId, contents: &[(&str, Written)]) -> Copied {
    let copied = harness[client].copy(Board::Clipboard, contents);
    harness.settle();
    copied
}

/// Pastes something to its end.
fn paste(harness: &mut Harness, client: ClientId, board: Board, mime: &str) -> Vec<u8> {
    let pasted = harness[client].paste(board, mime);
    harness.settle();
    let bytes = harness[client].pasted(pasted);
    bytes.expect("it is complete").to_vec()
}

fn offered(harness: &mut Harness, client: ClientId, board: Board) -> Vec<String> {
    let offered = harness[client].offered(board);
    offered.unwrap_or_default().to_vec()
}

/// Lets a program end some time after it did something.
fn end(harness: &mut Harness, client: ClientId) {
    harness.advance(Duration::from_millis(100));
    harness[client].crash();
    harness.settle();
    harness.show();
}

/// Clicks into the window at this place.
fn click(harness: &mut Harness, x: f64) {
    harness.point(x, 30.0);
    harness.press_button(LEFT);
    harness.release_button(LEFT);
}

/// Something that is too long for a pipe and has no two equal parts.
fn picture(len: usize) -> Vec<u8> {
    let numbers = (0u32..).flat_map(u32::to_le_bytes);
    numbers.take(len).collect()
}

#[test]
fn what_one_program_copies_another_can_paste() {
    let mut harness = harness("exchange", "");
    let tool = harness.connect();
    let first = open(&mut harness);
    let second = open(&mut harness);
    harness[second].copy(Board::Clipboard, &[(TEXT, "copied".into())]);
    harness[second].copy(Board::Primary, &[(TEXT, "selected".into())]);
    harness.settle();
    assert_eq!(harness[first].offered(Board::Clipboard), None);

    click(&mut harness, 25.0);
    for (client, board, text) in [
        (first, Board::Clipboard, "copied"),
        (first, Board::Primary, "selected"),
        (tool, Board::ToolClipboard, "copied"),
        (tool, Board::ToolPrimary, "selected"),
        (tool, Board::OldToolClipboard, "copied"),
        (tool, Board::OldToolPrimary, "selected"),
    ] {
        let pasted = paste(&mut harness, client, board, TEXT);
        assert_eq!(pasted, text.as_bytes(), "{board:?}");
    }
}

#[test]
fn a_tool_can_copy_without_the_focus() {
    let mut harness = harness("tool", "");
    let tool = harness.connect();
    let client = open(&mut harness);
    for (from, to) in [
        (Board::ToolClipboard, Board::Clipboard),
        (Board::ToolPrimary, Board::Primary),
        (Board::OldToolClipboard, Board::Clipboard),
        (Board::OldToolPrimary, Board::Primary),
    ] {
        let text = format!("{from:?}");
        harness[tool].copy(from, &[(TEXT, text.as_str().into())]);
        harness.settle();
        assert_eq!(paste(&mut harness, client, to, TEXT), text.as_bytes());
    }
}

#[test]
fn a_program_without_the_focus_cannot_copy() {
    let mut harness = harness("background", "");
    let first = open(&mut harness);
    let second = open(&mut harness);
    copy(&mut harness, first, &[(TEXT, "sneaky".into())]);
    assert_eq!(harness[second].offered(Board::Clipboard), None);
}

#[test]
fn a_program_that_begins_to_listen_late_can_paste() {
    let mut harness = harness("late", "");
    let client = open(&mut harness);
    copy(&mut harness, client, &[(TEXT, "early".into())]);
    harness[client].renew_selections();
    harness.settle();
    assert_eq!(offered(&mut harness, client, Board::Clipboard), [TEXT]);
}

#[test]
fn text_and_a_picture_outlive_their_program() {
    let mut harness = harness("outlive", "");
    let other = open(&mut harness);
    let client = open(&mut harness);
    let png = picture(3 * MEGABYTE);
    let contents = [
        (PNG, Written::Bytes(png.clone())),
        (TEXT, "a caption".into()),
        ("application/x-own", "own".into()),
    ];
    copy(&mut harness, client, &contents);
    end(&mut harness, client);

    let types = offered(&mut harness, other, Board::Clipboard);
    assert_eq!(types, [TEXT, PNG, "application/x-own"]);
    for _ in 0..2 {
        assert_eq!(
            paste(&mut harness, other, Board::Clipboard, TEXT),
            b"a caption"
        );
        let pasted = paste(&mut harness, other, Board::Clipboard, PNG);
        assert!(pasted == png, "the picture is another one");
    }
}

#[test]
fn a_program_stays_the_source_of_what_it_copied() {
    let mut harness = harness("source", "");
    let client = open(&mut harness);
    let copied = copy(&mut harness, client, &[(TEXT, "mine".into())]);
    harness.advance(Duration::from_secs(20));
    assert!(!harness[client].is_replaced(copied));
    paste(&mut harness, client, Board::Clipboard, TEXT);
    assert_eq!(harness[client].asked(copied), [TEXT, TEXT]);
}

#[test]
fn content_that_was_cut_off_is_not_kept() {
    let mut harness = harness("cut-off", "");
    let other = open(&mut harness);
    let client = open(&mut harness);
    let contents = [
        (TEXT, "all of it".into()),
        (PNG, Written::Unfinished(picture(100))),
    ];
    copy(&mut harness, client, &contents);
    end(&mut harness, client);
    assert_eq!(offered(&mut harness, other, Board::Clipboard), [TEXT]);
}

#[test]
fn a_type_without_content_is_not_kept() {
    let mut harness = harness("nothing", "");
    let other = open(&mut harness);
    let client = open(&mut harness);
    copy(
        &mut harness,
        client,
        &[(TEXT, "".into()), ("text/html", "<b>".into())],
    );
    end(&mut harness, client);
    let types = offered(&mut harness, other, Board::Clipboard);
    assert_eq!(types, ["text/html"]);
}

#[test]
fn content_that_ends_together_with_its_program_is_not_kept() {
    let mut harness = harness("killed", "");
    let other = open(&mut harness);
    let client = open(&mut harness);
    copy(&mut harness, client, &[(TEXT, "only the first h".into())]);
    harness[client].crash();
    harness.settle();
    assert_eq!(harness[other].offered(Board::Clipboard), None);
}

#[test]
fn content_that_is_too_large_is_not_kept() {
    let mut harness = harness("large", "");
    let other = open(&mut harness);
    let client = open(&mut harness);
    let contents = [
        (TEXT, Written::Zeros(1 << 30)),
        ("text/html", Written::Zeros(12 << 20)),
        ("a/too-much-for-the-rest", Written::Zeros(5 << 20)),
        ("a/small-one", "small".into()),
    ];
    copy(&mut harness, client, &contents);
    end(&mut harness, client);
    let types = offered(&mut harness, other, Board::Clipboard);
    assert_eq!(types, ["text/html", "a/small-one"]);
}

#[test]
fn a_program_that_does_not_write_is_not_asked_for_ever() {
    let mut harness = harness("silent", "");
    let other = open(&mut harness);
    let client = open(&mut harness);
    let contents = [
        (TEXT, "quick".into()),
        (PNG, Written::Unfinished(Vec::new())),
        ("a/later-one", "later".into()),
    ];
    let copied = copy(&mut harness, client, &contents);
    harness.advance(PATIENCE);
    assert_eq!(harness[client].asked(copied), [TEXT, PNG]);
    end(&mut harness, client);
    assert_eq!(offered(&mut harness, other, Board::Clipboard), [TEXT]);
}

#[test]
fn only_one_format_of_a_picture_is_read() {
    let mut harness = harness("formats", "");
    let client = open(&mut harness);
    let types = ["image/bmp", "image/svg+xml", PNG, "image/tiff"];
    let contents = types.map(|mime| (mime, "a picture".into()));
    let copied = copy(&mut harness, client, &contents);
    assert_eq!(harness[client].asked(copied), [PNG, "image/svg+xml"]);
}

#[test]
fn only_the_latest_of_two_quick_copies_is_kept() {
    let mut harness = harness("quick", "");
    let other = open(&mut harness);
    let client = open(&mut harness);
    let first = [(TEXT, "first".into()), ("a/first", "first".into())];
    let first = harness[client].copy(Board::Clipboard, &first);
    harness[client].copy(Board::Clipboard, &[(TEXT, "second".into())]);
    harness.settle();
    assert!(harness[client].is_replaced(first));
    end(&mut harness, client);
    assert_eq!(offered(&mut harness, other, Board::Clipboard), [TEXT]);
    assert_eq!(
        paste(&mut harness, other, Board::Clipboard, TEXT),
        b"second"
    );
}

#[test]
fn passwords_are_not_kept() {
    let mut harness = harness("password", "");
    let other = open(&mut harness);
    let client = open(&mut harness);
    let contents = [(TEXT, "hunter2".into()), (SECRET, "secret".into())];
    let copied = copy(&mut harness, client, &contents);
    assert!(harness[client].asked(copied).is_empty());
    end(&mut harness, client);
    assert_eq!(harness[other].offered(Board::Clipboard), None);
}

#[test]
fn a_program_can_empty_the_clipboard() {
    let mut harness = harness("empty", "");
    let client = open(&mut harness);
    let copied = copy(&mut harness, client, &[(TEXT, "gone".into())]);
    harness.advance(Duration::from_secs(1));
    harness[client].clear_clipboard();
    harness[client].withdraw(copied);
    harness.settle();
    assert_eq!(harness[client].offered(Board::Clipboard), None);
}

#[test]
fn a_program_that_withdraws_its_copy_can_still_paste_it() {
    let mut harness = harness("withdraw", "");
    let client = open(&mut harness);
    let copied = copy(&mut harness, client, &[(TEXT, "still here".into())]);
    harness.advance(Duration::from_secs(1));
    harness[client].withdraw(copied);
    harness.settle();
    let pasted = paste(&mut harness, client, Board::Clipboard, TEXT);
    assert_eq!(pasted, b"still here");
}

#[test]
fn rules_decide_whose_copies_are_kept() {
    let rule = |app_id: &str, keep: bool| {
        format!(
            "{{ windows = [{{ app_id = \"{app_id}\" }}], live = {{ keep_clipboard = {keep} }} }}"
        )
    };
    let rules = format!(
        "rules = [{}, {}]",
        rule("vault", false),
        rule("notes", true)
    );
    for (keep, windows, expected) in [
        (true, vec!["program"], true),
        (true, vec!["vault"], false),
        (true, vec!["vault", "program"], false),
        (false, vec!["program"], false),
        (false, vec!["notes"], true),
    ] {
        let settings = format!("clipboard = {{ keep = {keep} }}\n{rules}");
        let mut harness = harness("rules", &settings);
        let other = open(&mut harness);
        let client = harness.connect();
        for window in &windows {
            open_window(&mut harness, client, window);
        }
        copy(&mut harness, client, &[(TEXT, "text".into())]);
        end(&mut harness, client);
        let is_kept = harness[other].offered(Board::Clipboard).is_some();
        assert_eq!(is_kept, expected, "{keep} {windows:?}");
    }
}

#[test]
fn what_a_tool_copies_is_not_kept() {
    for board in [Board::ToolClipboard, Board::OldToolClipboard] {
        let mut harness = harness("not-from-tools", "");
        let client = open(&mut harness);
        let tool = harness.connect();
        harness[tool].copy(board, &[(TEXT, "from somewhere".into())]);
        harness.settle();
        end(&mut harness, tool);
        assert_eq!(harness[client].offered(Board::Clipboard), None);
    }
}

#[test]
fn what_is_only_selected_can_be_kept_from_others() {
    let mut harness = harness("no-primary", "clipboard = { primary = false }");
    let tool = harness.connect();
    let client = open(&mut harness);
    let offers = harness[client].offers();
    assert!(!offers.contains("zwp_primary_selection_device_manager_v1"));
    harness[tool].copy(Board::ToolPrimary, &[(TEXT, "selected".into())]);
    harness.settle();
    assert_eq!(harness[tool].offered(Board::ToolPrimary), None);
}

#[test]
fn turning_the_primary_selection_off_takes_it_away() {
    let mut harness = harness("primary-off", "");
    let client = open(&mut harness);
    harness[client].copy(Board::Primary, &[(TEXT, "selected".into())]);
    harness.settle();
    assert!(harness[client].offered(Board::Primary).is_some());

    let mut config = transom_config::Config::default();
    config.clipboard.has_primary = false;
    harness.configure(&config);
    harness.settle();
    let tool = harness.connect();
    assert_eq!(harness[tool].offered(Board::ToolPrimary), None);
    harness[client].copy(Board::Primary, &[(TEXT, "again".into())]);
    harness.settle();
    assert_eq!(harness[tool].offered(Board::ToolPrimary), None);
}

#[test]
fn a_program_that_never_reads_is_cut_off_and_disturbs_nobody() {
    let mut harness = harness("stuck", "");
    let other = open(&mut harness);
    let client = open(&mut harness);
    let png = picture(MEGABYTE);
    copy(&mut harness, client, &[(PNG, Written::Bytes(png.clone()))]);
    end(&mut harness, client);

    let stuck = harness[other].paste_without_reading(Board::Clipboard, PNG);
    harness.settle();
    assert!(paste(&mut harness, other, Board::Clipboard, PNG) == png);
    harness.advance(PATIENCE);
    harness[other].read(stuck);
    harness.settle();
    let pasted = harness[other].pasted(stuck);
    assert!(pasted.expect("it is cut off").len() < png.len());
}

#[test]
fn many_programs_that_never_read_do_not_stop_the_next_one() {
    let mut harness = harness("crowd", "");
    let other = open(&mut harness);
    let client = open(&mut harness);
    let png = picture(MEGABYTE);
    copy(&mut harness, client, &[(PNG, Written::Bytes(png.clone()))]);
    end(&mut harness, client);

    let first = harness[other].paste_without_reading(Board::Clipboard, PNG);
    for _ in 0..100 {
        harness[other].paste_without_reading(Board::Clipboard, PNG);
    }
    harness.settle();
    assert!(paste(&mut harness, other, Board::Clipboard, PNG) == png);
    harness[other].read(first);
    harness.settle();
    let pasted = harness[other].pasted(first);
    assert!(pasted.expect("it made room").len() < png.len());
}

#[test]
fn a_program_that_reads_slowly_gets_everything() {
    let mut harness = harness("slow", "");
    let other = open(&mut harness);
    let client = open(&mut harness);
    let png = picture(MEGABYTE / 2);
    copy(&mut harness, client, &[(PNG, Written::Bytes(png.clone()))]);
    end(&mut harness, client);

    let pasted = harness[other].paste_without_reading(Board::Clipboard, PNG);
    for _ in 0..4 {
        harness.advance(Duration::from_secs(3));
        harness[other].read_part(pasted, 60_000);
    }
    harness[other].read(pasted);
    harness.settle();
    assert!(harness[other].pasted(pasted) == Some(&png));
}

#[test]
fn a_newer_copy_that_is_kept_ends_the_pasting_of_the_older_one() {
    let mut harness = harness("newer", "");
    let [first, other, second] = [(); 3].map(|()| open(&mut harness));
    let png = picture(MEGABYTE);
    copy(&mut harness, second, &[(PNG, Written::Bytes(png.clone()))]);
    end(&mut harness, second);
    let pasted = harness[other].paste_without_reading(Board::Clipboard, PNG);
    click(&mut harness, 25.0);
    copy(&mut harness, first, &[(TEXT, "newer".into())]);
    end(&mut harness, first);
    harness[other].read(pasted);
    harness.settle();
    let pasted = harness[other].pasted(pasted);
    assert!(pasted.expect("it ended").len() < png.len());
}

/// The byte that everything in one copy consists of tells which copy it is.
fn mark(copies: usize) -> u8 {
    u8::try_from(copies % 255).expect("the remainder is small") + 1
}

fn some_content(u: &mut Unstructured<'_>, mark: u8) -> Result<Written> {
    let bytes = |len| vec![mark; len];
    Ok(match u.int_in_range(0..=5)? {
        0 => Written::Unfinished(bytes(10)),
        1 => Written::Bytes(bytes(200_000)),
        2 => Written::Bytes(Vec::new()),
        _ => Written::Bytes(bytes(10)),
    })
}

/// Lets programs copy, paste and end at random, and looks after each end
/// whether what is left is whole and from the last copy.
fn play(u: &mut Unstructured<'_>) -> Result<()> {
    const TYPES: [&str; 4] = [TEXT, PNG, "text/html", SECRET];
    let mut harness = harness("random", "");
    let witness = harness.connect();
    open_window(&mut harness, witness, "witness");
    let mut clients = Vec::new();
    let mut last: Option<(ClientId, Vec<(&str, Written)>)> = None;
    let mut copies = 0;
    while !u.is_empty() {
        match u.int_in_range(0..=6)? {
            0 if clients.len() < 3 => clients.push(open(&mut harness)),
            1 | 2 if !clients.is_empty() => {
                let client = *clients.last().expect("there is one");
                copies += 1;
                let mut contents = Vec::new();
                for mime in TYPES {
                    if u.ratio(1, if mime == SECRET { 8 } else { 2 })? {
                        contents.push((mime, some_content(u, mark(copies))?));
                    }
                }
                harness[client].copy(Board::Clipboard, &contents);
                if u.arbitrary()? {
                    harness.settle();
                }
                last = Some((client, contents));
            }
            3 => harness.advance(Duration::from_millis(u.int_in_range(1..=3000)?)),
            4 => {
                let types = offered(&mut harness, witness, Board::Clipboard);
                if let Some(mime) = types.first() {
                    harness[witness].paste_without_reading(Board::Clipboard, mime);
                }
            }
            5 if !clients.is_empty() => {
                let client = clients.pop().expect("there is one");
                harness.settle();
                harness[client].crash();
                harness.show();
                let Some((owner, contents)) = &last else {
                    continue;
                };
                if *owner != client || !clients.is_empty() {
                    continue;
                }
                let types = offered(&mut harness, witness, Board::Clipboard);
                assert!(types.iter().all(|mime| mime != SECRET));
                for mime in types {
                    let pasted = paste(&mut harness, witness, Board::Clipboard, &mime);
                    let mut contents = contents.iter();
                    let (_, written) = contents
                        .find(|(known, _)| *known == mime)
                        .expect("it is from the last copy");
                    assert!(matches!(written, Written::Bytes(bytes) if *bytes == pasted));
                }
            }
            _ => harness.settle(),
        }
    }
    Ok(())
}

#[test]
fn no_order_of_copies_and_ends_leaves_something_broken() {
    arbtest::arbtest(play).budget_ms(1_000);
}
