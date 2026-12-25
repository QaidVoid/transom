//! The keys, buttons and scroll steps that a bind waits for.

use transom_core::Direction;
use xkbcommon::xkb::{self, Keysym};

/// The modifiers that count for a bind. Caps Lock and Num Lock do not.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(missing_docs, reason = "each field is the key of the same name")]
pub struct Modifiers {
    pub logo: bool,
    pub alt: bool,
    pub alt_gr: bool,
    pub ctrl: bool,
    pub shift: bool,
}

impl Modifiers {
    /// Whether all modifiers of `other` are held here too.
    pub(crate) fn include(self, other: Self) -> bool {
        self.logo >= other.logo
            && self.alt >= other.alt
            && self.alt_gr >= other.alt_gr
            && self.ctrl >= other.ctrl
            && self.shift >= other.shift
    }
}

/// What is pressed or turned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// A key by the symbol that it gives without modifiers.
    Symbol(Keysym),
    /// A key by its XKB code, whatever symbol it gives.
    Code(u32),
    /// A mouse button by its Linux code.
    Button(u32),
    /// One step of a wheel.
    Scroll(Direction),
}

/// A trigger together with the modifiers that are held, no more and no less.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stroke {
    /// The modifiers.
    pub modifiers: Modifiers,
    /// What is pressed while they are held.
    pub trigger: Trigger,
}

impl Stroke {
    /// The names of everything that is held, with the trigger at the end.
    pub fn names(&self) -> Vec<String> {
        let held = self.modifiers;
        let modifiers = [
            (held.logo, "Super"),
            (held.ctrl, "Ctrl"),
            (held.alt, "Alt"),
            (held.alt_gr, "AltGr"),
            (held.shift, "Shift"),
        ];
        let modifiers = modifiers.into_iter().filter(|(is_held, _)| *is_held);
        let names = modifiers.map(|(_, name)| name.to_owned());
        names.chain([self.trigger.name()]).collect()
    }
}

impl Trigger {
    fn name(self) -> String {
        let known = POINTER.iter().find(|(_, trigger)| *trigger == self);
        match self {
            Self::Symbol(Keysym::space) => "Space".to_owned(),
            Self::Symbol(Keysym::Prior) => "PageUp".to_owned(),
            Self::Symbol(Keysym::Next) => "PageDown".to_owned(),
            Self::Symbol(symbol) => match symbol.key_char() {
                Some(sign) if !sign.is_whitespace() && !sign.is_control() => {
                    sign.to_uppercase().collect()
                }
                _ => {
                    let name = xkb::keysym_get_name(symbol);
                    name.strip_prefix("XF86").unwrap_or(&name).to_owned()
                }
            },
            Self::Code(code) => format!("code:{code}"),
            Self::Button(_) | Self::Scroll(_) if known.is_some() => {
                known.map_or_else(String::new, |(name, _)| (*name).to_owned())
            }
            Self::Button(code) => format!("button:{code}"),
            Self::Scroll(direction) => format!("{direction:?}"),
        }
    }
}

/// Why the text of a bind names no keys.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum KeyError {
    /// A name is missing, as in `Mod+`.
    Missing,
    /// Nothing but modifiers.
    OnlyModifiers,
    /// This is not a modifier.
    Modifier(String),
    /// This is not a key, a button or a scroll step.
    Trigger(String),
}

const MODIFIERS: [&str; 7] = ["Mod", "Super", "Alt", "AltGr", "Ctrl", "Control", "Shift"];

const POINTER: [(&str, Trigger); 9] = [
    ("MouseLeft", Trigger::Button(0x110)),
    ("MouseRight", Trigger::Button(0x111)),
    ("MouseMiddle", Trigger::Button(0x112)),
    ("MouseBack", Trigger::Button(0x113)),
    ("MouseForward", Trigger::Button(0x114)),
    ("ScrollUp", Trigger::Scroll(Direction::Up)),
    ("ScrollDown", Trigger::Scroll(Direction::Down)),
    ("ScrollLeft", Trigger::Scroll(Direction::Left)),
    ("ScrollRight", Trigger::Scroll(Direction::Right)),
];

/// Reads strokes such as `Mod+K, Mod+C`. `main` is the modifier that `Mod`
/// stands for.
pub(crate) fn parse(text: &str, main: Modifiers) -> Result<Vec<Stroke>, KeyError> {
    text.split(',')
        .map(|stroke| parse_stroke(stroke, main))
        .collect()
}

fn parse_stroke(text: &str, main: Modifiers) -> Result<Stroke, KeyError> {
    let mut modifiers = Modifiers::default();
    let mut names = text.split('+').map(str::trim).peekable();
    while let Some(name) = names.next() {
        if name.is_empty() {
            return Err(KeyError::Missing);
        }
        if names.peek().is_none() {
            let trigger = parse_trigger(name, main)?;
            return Ok(Stroke { modifiers, trigger });
        }
        add_modifier(&mut modifiers, name, main)
            .ok_or_else(|| KeyError::Modifier(name.to_owned()))?;
    }
    Err(KeyError::Missing)
}

fn add_modifier(modifiers: &mut Modifiers, name: &str, main: Modifiers) -> Option<()> {
    match name.to_ascii_lowercase().as_str() {
        "mod" => {
            modifiers.logo |= main.logo;
            modifiers.alt |= main.alt;
        }
        "super" => modifiers.logo = true,
        "alt" => modifiers.alt = true,
        "altgr" => modifiers.alt_gr = true,
        "ctrl" | "control" => modifiers.ctrl = true,
        "shift" => modifiers.shift = true,
        _ => return None,
    }
    Some(())
}

fn parse_trigger(name: &str, main: Modifiers) -> Result<Trigger, KeyError> {
    if add_modifier(&mut Modifiers::default(), name, main).is_some() {
        return Err(KeyError::OnlyModifiers);
    }
    let pointer = POINTER
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(name))
        .map(|(_, trigger)| *trigger);
    let numbered = || {
        let (kind, number) = name.split_once(':')?;
        let number = number.parse().ok()?;
        match kind {
            "code" => Some(Trigger::Code(number)),
            "button" => Some(Trigger::Button(number)),
            _ => None,
        }
    };
    pointer
        .or_else(numbered)
        .or_else(|| symbol(name).map(Trigger::Symbol))
        .ok_or_else(|| KeyError::Trigger(name.to_owned()))
}

/// The symbol with this name, or the one that writes this character. A letter
/// is always the small one, which is what its key gives without modifiers.
fn symbol(name: &str) -> Option<Keysym> {
    let mut characters = name.chars().flat_map(char::to_lowercase);
    let symbol = match (characters.next(), characters.next()) {
        (Some('\0'), _) | (None, _) => return None,
        (Some(character), None) => xkb::utf32_to_keysym(character.into()),
        _ if name.contains('\0') => return None,
        _ => xkb::keysym_from_name(name, xkb::KEYSYM_CASE_INSENSITIVE),
    };
    (symbol != Keysym::NoSymbol).then_some(symbol)
}

impl KeyError {
    pub(crate) fn message(&self) -> String {
        match self {
            Self::Missing => "a key is missing here".to_owned(),
            Self::OnlyModifiers => "this needs a key after the modifiers".to_owned(),
            Self::Modifier(name) => format!("`{name}` is not a modifier"),
            Self::Trigger(name) => format!("there is no key named `{name}`"),
        }
    }

    /// What the user may have meant. This compares the name with every known
    /// one, so it is too slow for thousands of errors.
    pub(crate) fn help(&self) -> Option<String> {
        let (name, known) = match self {
            Self::Missing => {
                return Some("the key `+` is named `plus` and the key `,` is named `comma`".into());
            }
            Self::OnlyModifiers => return None,
            Self::Modifier(name) => (name, MODIFIERS.map(str::to_owned).to_vec()),
            Self::Trigger(name) => (name, trigger_names()),
        };
        let name = name.to_lowercase();
        known
            .into_iter()
            .map(|known| (edit_distance(&name, &known.to_lowercase()), known))
            .filter(|(distance, known)| *distance <= known.len().div_ceil(4))
            .min()
            .map(|(_, known)| format!("did you mean `{known}`?"))
    }
}

/// The names of the keys on usual keyboards, and of buttons and scroll steps.
fn trigger_names() -> Vec<String> {
    const LATIN: std::ops::RangeInclusive<u32> = 0x20..=0xff;
    const FUNCTION: std::ops::RangeInclusive<u32> = 0xfe00..=0xffff;
    const MULTIMEDIA: std::ops::RangeInclusive<u32> = 0x1008_fe00..=0x1008_ffff;
    LATIN
        .chain(FUNCTION)
        .chain(MULTIMEDIA)
        .map(|code| xkb::keysym_get_name(Keysym::new(code)))
        .filter(|name| !name.starts_with("0x"))
        .chain(POINTER.iter().map(|(name, _)| (*name).to_owned()))
        .collect()
}

/// How many letters have to change to get from one name to the other.
fn edit_distance(from: &str, to: &str) -> usize {
    let mut row: Vec<usize> = (0..=to.chars().count()).collect();
    for (index, a) in from.chars().enumerate() {
        let mut diagonal = std::mem::replace(&mut row[0], index + 1);
        for (column, b) in to.chars().enumerate() {
            let changed = diagonal + usize::from(a != b);
            diagonal = row[column + 1];
            row[column + 1] = changed.min(diagonal + 1).min(row[column] + 1);
        }
    }
    row.last().copied().unwrap_or_default()
}
