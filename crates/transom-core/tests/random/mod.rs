//! Random inputs for the model, and what is true after every one of them.
//!
//! The tests and the fuzz target share this, so a case that one of them finds
//! can be given to the other.

use std::collections::{BTreeMap, BTreeSet};

use arbitrary::{Result, Unstructured};
use transom_core::{
    Action, Anchor, Axis, Centering, Change, Direction, DragKind, FixedWorkspace, FloatCommand,
    FloatingPlace, FloatingSettings, Gaps, Grip, Handling, Input, LayoutKind, Length, Limits,
    NewOutput, NewWindow, Origin, OutputId, OutputIdentity, OutputRef, Part, Permissions, Pin,
    PinTo, Placement, Plan, Point, Raise, Rect, ScratchpadSettings, ScrollerSettings, Settings,
    Size, Spot, State, Step, Switch, TileSettings, ViewChange, Window, WindowCommand, WindowId,
    WindowRef, WindowState, WorkspaceId, WorkspaceRef,
};

/// The furthest that a window can be from the middle.
const FAR: i32 = 1 << 24;

type Bytes<'a, 'b> = &'a mut Unstructured<'b>;

/// A state, and what somebody who gives it inputs knows about it.
#[derive(Default)]
pub(crate) struct Desk {
    state: State,
    settings: Settings,
    windows: BTreeSet<WindowId>,
    /// How often each pair of actions had its effect and was undone.
    pub(crate) undone: BTreeMap<&'static str, usize>,
}

/// Applies inputs until the bytes are used up.
pub(crate) fn run(bytes: Bytes) -> Result<Desk> {
    let mut desk = Desk::default();
    while !bytes.is_empty() {
        let input = desk.input(bytes)?;
        desk.apply(input);
        match bytes.int_in_range(0..=7)? {
            0 | 1 => desk.undo(bytes)?,
            2 => desk.drag(bytes)?,
            _ => {}
        }
    }
    Ok(desk)
}

fn by_user(action: Action) -> Input {
    Input::Action {
        action,
        origin: Origin::User,
        permissions: Permissions::default(),
    }
}

impl Desk {
    fn apply(&mut self, input: Input) {
        let before = self.state.clone();
        let mut twin = before.clone();
        let result = self.state.apply(input.clone());
        assert_eq!(twin.apply(input.clone()), result, "{input:?}");
        assert_eq!(twin, self.state, "{input:?}");

        match (&result, &input) {
            (Err(_), _) => assert_eq!(self.state, before, "{input:?}"),
            (Ok(changes), _) if *changes == Default::default() => {
                assert_eq!(self.state, before, "{input:?}");
            }
            (Ok(changes), Input::WindowOpened(_)) => self.windows.extend(changes.new_window),
            (Ok(_), Input::WindowClosed(window)) => {
                self.windows.remove(window);
            }
            (Ok(_), Input::Configured(settings)) => self.settings = settings.clone(),
            _ => {}
        }
        self.check(&input);
    }

    fn plan(&self, id: WorkspaceId) -> Plan {
        plan(&self.state, id)
    }

    fn check(&self, input: &Input) {
        let known: BTreeSet<_> = self.state.windows().map(|(id, _)| id).collect();
        assert_eq!(known, self.windows, "{input:?}");
        let shown: Vec<_> = self.state.outputs().collect();
        let shown = shown.iter().flat_map(|(_, output)| {
            let id = output.shown().expect("an output shows a workspace");
            let ids = [Some(id), output.above()].into_iter().flatten();
            ids.map(|id| (id, output.area, output.usable, self.plan(id)))
        });
        let shown: Vec<_> = shown.collect();

        for (id, window) in self.state.windows() {
            assert!(self.state.workspace(window.home).is_some(), "{input:?}");
            assert!(self.state.workspace(window.at).is_some(), "{input:?}");
            assert!(ancestors(&self.state, id).count() <= 32, "{input:?}");
            let plans = shown.iter().map(|(.., plan)| plan);
            let presentations = plans.filter(|plan| plan.placement(id).is_some());
            assert!(presentations.count() <= 1, "{input:?} {id:?}");
            let root = ancestors(&self.state, id).last().map(|(_, root)| root);
            let is_ordinary =
                root.is_some_and(|root| root.pin.is_none() && root.scratchpad.is_none());
            assert!(!is_ordinary || window.home == window.at, "{input:?} {id:?}");
        }
        for (id, area, usable, plan) in &shown {
            self.check_plan(input, *id, [*area, *usable], plan);
        }
        self.check_focus(input);
    }

    fn check_focus(&self, input: &Input) {
        let current = self.state.current_workspace();
        let plan = self.plan(current);
        let focused = self.state.focused_window();
        let accepts = |id: WindowId| self.window(id).accepts_focus;
        let mut placed = plan.placements.iter();
        assert!(
            focused.is_some() || !placed.any(|other| other.is_visible && accepts(other.window)),
            "{input:?} {plan:?}"
        );
        let Some(id) = focused else {
            return;
        };
        assert!(accepts(id) && self.window(id).at == current, "{input:?}");
        assert!(ancestors(&self.state, id).all(|(_, window)| !window.is_minimized));
        let has_moving_view = self.workspace_layout(current) == LayoutKind::Scroller
            && ancestors(&self.state, id).any(|(_, window)| !window.is_floating)
            && plan.fullscreen != Some(id);
        if let Some(placement) = plan.placement(id) {
            let is_seen = placement.is_visible || has_moving_view || plan.overflow;
            assert!(is_seen, "{input:?} {id:?} {plan:?}");
        }
    }

    /// The layout that arranges the tiles of a workspace, as far as anybody
    /// outside can tell. Below a floating workspace it can be any.
    fn workspace_layout(&self, id: WorkspaceId) -> LayoutKind {
        let layout = self.state.workspace(id).map(|workspace| workspace.layout());
        match layout {
            Some(LayoutKind::Floating) | None => LayoutKind::Scroller,
            Some(layout) => layout,
        }
    }

    fn check_plan(&self, input: &Input, id: WorkspaceId, [area, usable]: [Rect; 2], plan: &Plan) {
        for placement in &plan.placements {
            let rect = placement.rect;
            let edges = [rect.left(), rect.top(), rect.right(), rect.bottom()];
            assert!(!rect.is_empty(), "{input:?} {plan:?}");
            assert!(edges.iter().all(|edge| (-FAR..=FAR).contains(edge)));
        }
        if let Some(window) = plan.fullscreen {
            assert_eq!(plan.placement(window).map(|it| it.rect), Some(area));
        }

        let (floating, tiles): (Vec<&Placement>, Vec<&Placement>) = plan
            .placements
            .iter()
            .partition(|placement| self.window(placement.window).is_floating);
        for placement in floating {
            let (rect, id) = (placement.rect, placement.window);
            let reach =
                |length: i32, least: i32, space: i32| i64::from(length.min(least).min(space));
            let least =
                reach(rect.width(), 48, usable.width()) * reach(rect.height(), 24, usable.height());
            assert!(
                plan.fullscreen == Some(id) || rect.common(usable) >= least,
                "{input:?} {placement:?} {usable:?}"
            );
        }

        let is_large = |id| self.window(id).is_maximized || self.window(id).is_fullscreen;
        let seen = tiles.iter();
        let seen: Vec<_> = seen
            .filter(|tile| tile.is_visible && !is_large(tile.window))
            .collect();
        for (index, tile) in seen.iter().enumerate() {
            let mut others = seen[index + 1..].iter();
            assert!(
                others.all(|other| !tile.rect.overlaps(other.rect)),
                "{input:?} {plan:?}"
            );
        }
        if tiles.is_empty() || plan.overflow || tiles.iter().any(|tile| is_large(tile.window)) {
            return;
        }
        let (space, _) = self.settings.gaps.apply(usable, tiles.len());
        let rects = || tiles.iter().map(|tile| tile.rect);
        let around = Rect::new(
            rects().map(|rect| rect.left()).min().unwrap_or_default(),
            rects().map(|rect| rect.top()).min().unwrap_or_default(),
            0,
            0,
        );
        let end = |axis: Axis| match axis {
            Axis::Horizontal => rects().map(|rect| rect.right()).max(),
            Axis::Vertical => rects().map(|rect| rect.bottom()).max(),
        };
        let found = (
            (around.left(), end(Axis::Horizontal)),
            (around.top(), end(Axis::Vertical)),
        );
        let wide = (space.left(), Some(space.right()));
        let high = (space.top(), Some(space.bottom()));
        let layout = self.state.workspace(id).map(|workspace| workspace.layout());
        match layout {
            Some(LayoutKind::Tile) => assert_eq!(found, (wide, high), "{input:?} {plan:?}"),
            Some(LayoutKind::Monocle) => {
                assert!(rects().all(|rect| rect == space), "{input:?} {plan:?}");
            }
            Some(LayoutKind::Scroller) => assert!(
                found.1.0 >= high.0 && found.1.1 <= high.1,
                "{input:?} {space:?} {plan:?}"
            ),
            Some(LayoutKind::Floating) | None => {}
        }
    }

    fn window(&self, id: WindowId) -> &Window {
        self.state.window(id).expect("a placed window is open")
    }
}

fn plan(state: &State, id: WorkspaceId) -> Plan {
    let mut plan = Plan::default();
    state.arrange(id, &mut plan);
    plan
}

/// The rectangle that begins or ends where the old one does, apart from the
/// edge that was dragged.
fn expected(old: Rect, new: Rect, grip: Grip) -> Rect {
    let left = match grip {
        Grip::Start => old.right() - new.width(),
        Grip::None | Grip::End => old.left(),
    };
    Rect::new(left, new.top(), new.width(), new.height())
}

/// Fails with the lines that differ.
fn assert_same(one: &State, other: &State) {
    if one != other {
        let [one, other] = [one, other].map(|state| format!("{state:#?}"));
        let differ = one.lines().zip(other.lines()).filter(|(a, b)| a != b);
        let differ: Vec<_> = differ.take(20).collect();
        panic!("a drag that ended where it began changed something: {differ:#?}");
    }
}

fn ancestors(state: &State, id: WindowId) -> impl Iterator<Item = (WindowId, &Window)> {
    let next = |id: WindowId| state.window(id).map(|window| (id, window));
    std::iter::successors(next(id), move |(_, window)| next(window.parent?)).take(100)
}

/// Two actions of which the second undoes the first.
struct Pair {
    name: &'static str,
    first: Action,
    second: Vec<Action>,
    /// Whether the first can have its full effect in this state.
    is_possible: bool,
    /// Whether it had it, by the geometry of the window before and after.
    had_effect: fn(Option<Rect>, Option<Rect>) -> bool,
}

const NUDGE: i32 = 7;

impl Desk {
    /// Carries out one pair of actions on a copy, and compares where every
    /// window is. The active output has to be the chosen one, because an
    /// action chooses it and pinned windows follow. A scratchpad that hides
    /// without the focus does not come back.
    fn undo(&mut self, bytes: Bytes) -> Result<()> {
        let Some(id) = self.state.focused_window() else {
            return Ok(());
        };
        let mut pairs = self.pairs(id);
        pairs.retain(|pair| pair.is_possible);
        let is_chosen = self.state.chosen_output() == self.state.active_output();
        let hides = |(_, window): (WindowId, &Window)| {
            let name = window.scratchpad.as_ref();
            let settings = name.and_then(|name| self.settings.scratchpads.get(name));
            settings.is_some_and(|settings| settings.hides_without_focus)
        };
        if pairs.is_empty() || !is_chosen || self.state.windows().any(hides) {
            return Ok(());
        }
        let pair = bytes.choose_iter(pairs)?;
        let mut state = self.state.clone();
        let current = state.current_workspace();
        let rect = |state: &State| {
            let at = state.window(id)?.at;
            plan(state, at)
                .placement(id)
                .map(|placement| placement.rect)
        };
        let (before, places) = (rect(&state), self.geometry(&state));
        if state.apply(by_user(pair.first)).is_err()
            || !(pair.had_effect)(before, rect(&state))
            || state.workspace(current).is_none()
        {
            return Ok(());
        }
        for action in pair.second {
            let result = state.apply(by_user(action));
            assert!(result.is_ok(), "{} {result:?}", pair.name);
        }
        assert_eq!(self.geometry(&state), places, "{} {id:?}", pair.name);
        *self.undone.entry(pair.name).or_default() += 1;
        Ok(())
    }

    /// Whether a pinned window need not return when the active output shows
    /// another workspace and then the same one again. One that is dragged stays
    /// where it is, and one that two other outputs can show goes to the first.
    fn has_free_pins(&self) -> bool {
        let active = self.state.active_output();
        let has_choice = |window: &Window| {
            let Some(Pin::Workspaces(listed)) = &window.pin else {
                return false;
            };
            let others = self.state.outputs().filter(|(id, _)| Some(*id) != active);
            let shown = others.flat_map(|(_, output)| [output.shown(), output.above()]);
            let shown = shown.flatten();
            let is_candidate =
                |id: &WorkspaceId| listed.contains(id) || window.scratchpad.is_some();
            shown.filter(is_candidate).count() > 1
        };
        self.state.drag().is_some() || self.state.windows().any(|(_, window)| has_choice(window))
    }

    /// Where every window of the shown workspaces is. The view of a scroller
    /// is left out, because it moves with the focus and does not go back.
    fn geometry(&self, state: &State) -> BTreeMap<WindowId, Rect> {
        let mut places = BTreeMap::new();
        let shown = state.outputs().flat_map(|(_, output)| {
            let ids = [output.shown(), output.above()].into_iter().flatten();
            ids.map(move |id| (id, output))
        });
        for (id, output) in shown {
            let plan = plan(state, id);
            let is_strip = |placement: &Placement| {
                let id = placement.window;
                let window = state.window(id).expect("a placed window is open");
                let is_filling = window.is_maximized && placement.rect == output.usable;
                !(window.is_floating || is_filling || plan.fullscreen == Some(id))
            };
            let tiles = plan.placements.iter().filter(|tile| is_strip(tile));
            let start = tiles.map(|tile| tile.rect.left()).min().unwrap_or_default();
            let layout = state.workspace(id).map(|workspace| workspace.layout());
            let is_scrolling = matches!(layout, Some(LayoutKind::Scroller | LayoutKind::Floating));
            for placement in &plan.placements {
                let rect = placement.rect;
                let moves = is_scrolling && is_strip(placement);
                let left = rect.left() - if moves { start } else { 0 };
                let rect = Rect::new(left, rect.top(), rect.width(), rect.height());
                places.insert(placement.window, rect);
            }
        }
        places
    }

    fn pairs(&self, id: WindowId) -> Vec<Pair> {
        let state = &self.state;
        let window = self.window(id);
        let current = state.current_workspace();
        let layout = state.workspace(current).map(|workspace| workspace.layout());
        let shown = plan(state, current);
        let here = || state.windows().filter(|(_, other)| other.at == current);
        let is_plain = here().all(|(_, other)| !other.is_maximized && !other.is_fullscreen);
        let is_near = shown.placements.iter().all(|placement| {
            let rect = placement.rect;
            let sides = [rect.left(), rect.top(), rect.right(), rect.bottom()];
            sides.iter().all(|side| (-FAR / 2..FAR / 2).contains(side))
        });
        let is_placed = shown.placement(id).is_some() && is_near;
        let is_tile = is_placed && is_plain && !window.is_floating;
        let floats = is_placed && is_plain && window.is_floating && window.part.is_none();
        let is_own = window.parent.is_none() && window.pin.is_none() && window.scratchpad.is_none();
        let in_scroller = is_tile && layout == Some(LayoutKind::Scroller);
        let left = shown.placement(id).map(|placement| placement.rect.left());
        let has_column_before = shown
            .placements
            .iter()
            .any(|other| !self.window(other.window).is_floating && Some(other.rect.left()) < left);
        let focus = || Action::FocusWindow(WindowRef::Id(id));

        let always = |_, _| true;
        let changed = |before: Option<Rect>, after: Option<Rect>| before != after;
        let set = |state, switch| Action::SetState {
            window: Some(id),
            state,
            switch,
        };
        let state_pair = |name, value, is_possible| Pair {
            name,
            first: set(value, Switch::On),
            second: vec![set(value, Switch::Off)],
            is_possible,
            had_effect: always,
        };
        let change = |command| Action::ChangeWindow {
            window: Some(id),
            command,
        };
        let float = |command| Action::Float {
            window: Some(id),
            command,
        };
        let twice = |name, action: Action, is_possible| Pair {
            name,
            second: vec![action.clone()],
            first: action,
            is_possible,
            had_effect: always,
        };
        let by = |x, y| Point { x, y };
        let resize = |by| {
            float(FloatCommand::ResizeBy {
                x: Grip::End,
                y: Grip::End,
                by,
            })
        };
        let sideways = |direction| {
            change(WindowCommand::Move {
                direction,
                whole_group: true,
            })
        };
        let width = |by| change(WindowCommand::Width(Change::By(Length::Pixels(by))));
        let lay_out = |layout| Action::SetLayout {
            workspace: WorkspaceRef::Current,
            layout,
        };
        let arranged = layout.filter(|layout| *layout != LayoutKind::Floating);
        let others = LayoutKind::ALL.into_iter();
        let mut others = others.filter(|other| *other != LayoutKind::Floating);
        let other = others.find(|other| Some(*other) != layout);
        let hosted = state.workspace(current).and_then(|other| other.output);
        let hosted = hosted.and_then(|output| state.output(output));
        let hosted = hosted.filter(|output| output.above().is_none());
        let is_uncovered = state.outputs().all(|(_, output)| output.above().is_none());
        let mut own = state.workspaces().filter(|(_, workspace)| {
            let active = state.active_output();
            workspace.is_scratch && active.is_some() && workspace.output == active
        });
        let scratch = own
            .next()
            .and_then(|(_, workspace)| workspace.name.as_ref());
        let scratch = scratch.filter(|_| is_uncovered && !self.has_free_pins());
        let above = |switch| Action::ShowScratchWorkspace {
            name: scratch.cloned().unwrap_or_default(),
            switch,
        };
        let elsewhere = hosted.and_then(|output| {
            let mut others = output.workspaces().iter();
            others.find(|other| **other != current).copied()
        });

        vec![
            state_pair("maximize", WindowState::Maximized, !window.is_maximized),
            state_pair("fullscreen", WindowState::Fullscreen, !window.is_fullscreen),
            state_pair("minimize", WindowState::Minimized, is_placed && is_plain),
            Pair {
                name: "pin",
                first: Action::Pin {
                    window: Some(id),
                    to: Some(PinTo::Everywhere),
                },
                second: vec![Action::Pin {
                    window: Some(id),
                    to: None,
                }],
                is_possible: is_placed && is_own,
                had_effect: |before, after| before == after,
            },
            Pair {
                name: "scratchpad",
                first: Action::PutInScratchpad {
                    window: Some(id),
                    name: Some("undo".into()),
                },
                second: vec![
                    Action::PutInScratchpad {
                        window: Some(id),
                        name: None,
                    },
                    focus(),
                ],
                is_possible: is_placed && is_plain && is_own,
                had_effect: |_, after| after.is_none(),
            },
            twice(
                "float",
                float(FloatCommand::Set(Switch::Toggle)),
                is_placed && is_plain && (is_uncovered || window.pin.is_none()),
            ),
            twice(
                "full width",
                change(WindowCommand::ToggleFullWidth),
                in_scroller,
            ),
            twice("tabs", change(WindowCommand::ToggleTabbed), in_scroller),
            Pair {
                name: "move a column",
                first: sideways(Direction::Left),
                second: vec![sideways(Direction::Right)],
                is_possible: in_scroller && has_column_before,
                had_effect: always,
            },
            Pair {
                name: "count of masters",
                first: change(WindowCommand::MasterCount(1)),
                second: vec![change(WindowCommand::MasterCount(-1))],
                is_possible: is_tile && layout == Some(LayoutKind::Tile),
                had_effect: changed,
            },
            Pair {
                name: "move",
                first: float(FloatCommand::MoveBy(by(NUDGE, NUDGE))),
                second: vec![float(FloatCommand::MoveBy(by(-NUDGE, -NUDGE)))],
                is_possible: floats,
                had_effect: |before, after| {
                    let moved = |rect: Rect| (rect.left() + NUDGE, rect.top() + NUDGE, rect.size());
                    let is = |rect: Rect| (rect.left(), rect.top(), rect.size());
                    before.map(moved) == after.map(is)
                },
            },
            Pair {
                name: "resize",
                first: resize(by(NUDGE, NUDGE)),
                second: vec![resize(by(-NUDGE, -NUDGE))],
                is_possible: floats,
                had_effect: |before, after| {
                    let grown = |rect: Rect| {
                        let corner = (rect.left(), rect.top());
                        (corner, rect.width() + NUDGE, rect.height() + NUDGE)
                    };
                    let is = |rect: Rect| ((rect.left(), rect.top()), rect.width(), rect.height());
                    before.map(grown) == after.map(is)
                },
            },
            Pair {
                name: "snap",
                first: float(FloatCommand::Snap(Part::LowerRight)),
                second: vec![float(FloatCommand::Snap(Part::LowerRight))],
                is_possible: floats,
                had_effect: always,
            },
            Pair {
                name: "width",
                first: width(NUDGE),
                second: vec![width(-NUDGE)],
                is_possible: floats,
                had_effect: |before, after| {
                    let grown = before.map(|rect| rect.width() + NUDGE);
                    grown == after.map(|rect| rect.width())
                },
            },
            Pair {
                name: "layout",
                first: lay_out(other.unwrap_or_default()),
                second: vec![lay_out(arranged.unwrap_or_default())],
                is_possible: arranged.is_some() && is_near && is_plain,
                had_effect: always,
            },
            Pair {
                name: "show another workspace",
                first: Action::ShowWorkspace(WorkspaceRef::Id(elsewhere.unwrap_or(current))),
                second: vec![Action::ShowWorkspace(WorkspaceRef::Id(current)), focus()],
                is_possible: elsewhere.is_some() && is_plain && is_near && !self.has_free_pins(),
                had_effect: always,
            },
            Pair {
                name: "scratch workspace",
                first: above(Switch::On),
                second: vec![above(Switch::Off), focus()],
                is_possible: scratch.is_some() && is_plain && is_near,
                had_effect: always,
            },
        ]
    }
}

const NUMBERS: [i32; 9] = [0, 1, -50, 40, 300, 700, 3000, i32::MAX, i32::MIN];

fn number(bytes: Bytes) -> Result<i32> {
    bytes.choose(&NUMBERS).copied()
}

/// A point that is often on an output.
fn point(bytes: Bytes) -> Result<Point> {
    if bytes.ratio(1, 20)? {
        return Ok(Point {
            x: number(bytes)?,
            y: number(bytes)?,
        });
    }
    Ok(Point {
        x: bytes.int_in_range(-100..=4000)?,
        y: bytes.int_in_range(-100..=2000)?,
    })
}

fn size(bytes: Bytes) -> Result<Size> {
    Ok(Size {
        width: number(bytes)?,
        height: number(bytes)?,
    })
}

fn limits(bytes: Bytes) -> Result<Limits> {
    Ok(match bytes.int_in_range(0..=4)? {
        0 => Limits {
            min: size(bytes)?,
            max: size(bytes)?,
        },
        1 => {
            let size = size(bytes)?;
            Limits {
                min: size,
                max: size,
            }
        }
        _ => Limits::default(),
    })
}

fn length(bytes: Bytes) -> Result<Length> {
    Ok(if bytes.ratio(1, 2)? {
        Length::Pixels(number(bytes)?)
    } else {
        Length::Share(*bytes.choose(&[0, 300_000, 500_000, -200_000, i32::MAX, i32::MIN])?)
    })
}

fn change(bytes: Bytes) -> Result<Change> {
    let length = length(bytes)?;
    Ok(if bytes.ratio(1, 2)? {
        Change::To(length)
    } else {
        Change::By(length)
    })
}

fn anchor(bytes: Bytes) -> Result<Anchor> {
    let by = number(bytes)?;
    bytes
        .choose(&[Anchor::Start(by), Anchor::Center(by), Anchor::End(by)])
        .copied()
}

fn spot(bytes: Bytes) -> Result<Spot> {
    Ok(Spot {
        x: anchor(bytes)?,
        y: anchor(bytes)?,
        size: if bytes.ratio(1, 2)? {
            Some((length(bytes)?, length(bytes)?))
        } else {
            None
        },
    })
}

fn direction(bytes: Bytes) -> Result<Direction> {
    use Direction::{Down, Left, Right, Up};
    bytes.choose(&[Left, Right, Up, Down]).copied()
}

fn switch(bytes: Bytes) -> Result<Switch> {
    let all = [Switch::Toggle, Switch::On, Switch::Off];
    bytes.choose(&all).copied()
}

fn name(bytes: Bytes) -> Result<String> {
    Ok((*bytes.choose(&["a", "b", "c"])?).into())
}

fn scratch_workspaces(bytes: Bytes) -> Result<BTreeMap<String, Option<LayoutKind>>> {
    let mut workspaces = BTreeMap::new();
    for _ in 0..bytes.int_in_range(0..=2)? {
        let layout = maybe(bytes, |bytes| bytes.choose(&LayoutKind::ALL).copied())?;
        workspaces.insert(name(bytes)?, layout);
    }
    Ok(workspaces)
}

fn scratchpads(bytes: Bytes) -> Result<BTreeMap<String, ScratchpadSettings>> {
    let mut scratchpads = BTreeMap::new();
    for _ in 0..bytes.int_in_range(0..=3)? {
        let settings = ScratchpadSettings {
            has_program: bytes.ratio(3, 4)?,
            spot: maybe(bytes, spot)?,
            hides_without_focus: bytes.ratio(1, 3)?,
            is_everywhere: bytes.ratio(1, 3)?,
            group: maybe(bytes, |bytes| {
                Ok((*bytes.choose(&["one", "one", "other"])?).to_owned())
            })?,
        };
        scratchpads.insert(name(bytes)?, settings);
    }
    Ok(scratchpads)
}

fn identity(bytes: Bytes) -> Result<OutputIdentity> {
    Ok(OutputIdentity(
        (*bytes.choose(&["A", "B", "C", "V", "desk"])?).into(),
    ))
}

fn other_names(bytes: Bytes) -> Result<Vec<OutputIdentity>> {
    let names = maybe(bytes, |bytes| {
        Ok(vec![identity(bytes)?, OutputIdentity("desk".into())])
    })?;
    Ok(names.unwrap_or_default())
}

fn area(bytes: Bytes) -> Result<Rect> {
    let start = bytes.int_in_range(0..=4)? * 960;
    let width = *bytes.choose(&[1920, 1000, 300, 3, 0])?;
    let height = *bytes.choose(&[1080, 700, 200, 2, 0])?;
    Ok(Rect::new(start, 0, width, height))
}

fn maybe<T>(bytes: Bytes, make: impl FnOnce(Bytes) -> Result<T>) -> Result<Option<T>> {
    Ok(if bytes.ratio(1, 3)? {
        Some(make(bytes)?)
    } else {
        None
    })
}

fn settings(bytes: Bytes) -> Result<Settings> {
    let mut fixed = Vec::new();
    for _ in 0..bytes.int_in_range(0..=4)? {
        fixed.push(FixedWorkspace {
            number: bytes.int_in_range(1..=8)?,
            name: maybe(bytes, name)?,
            output: maybe(bytes, identity)?,
            layout: maybe(bytes, |bytes| bytes.choose(&LayoutKind::ALL).copied())?,
        });
    }
    Ok(Settings {
        fixed,
        dynamic: bytes.ratio(3, 4)?,
        show_again_goes_back: bytes.ratio(1, 4)?,
        focus_follows_pointer: bytes.arbitrary()?,
        gaps: Gaps {
            inner: bytes.int_in_range(0..=30)?,
            outer: bytes.int_in_range(0..=30)?,
            none_when_alone: bytes.arbitrary()?,
        },
        layout: *bytes.choose(&LayoutKind::ALL)?,
        scroller: ScrollerSettings {
            centering: *bytes.choose(&[
                Centering::Never,
                Centering::Always,
                Centering::OnOverflow,
            ])?,
            center_single: bytes.arbitrary()?,
            ..ScrollerSettings::default()
        },
        tile: TileSettings {
            side: direction(bytes)?,
            share: *bytes.choose(&[600_000, 300_000, 0, u32::MAX])?,
            masters: bytes.int_in_range(0..=3)?,
            new_is_master: bytes.arbitrary()?,
        },
        floating: FloatingSettings {
            place: *bytes.choose(&[
                FloatingPlace::Free,
                FloatingPlace::Center,
                FloatingPlace::Pointer,
            ])?,
            remember: bytes.ratio(3, 4)?,
            raise: *bytes.choose(&[Raise::Never, Raise::OnClick, Raise::OnFocus])?,
            snap: *bytes.choose(&[0, 12, 12, 100, i32::MAX, -1])?,
            drag_out: bytes.ratio(1, 4)?,
            pins_over_fullscreen: bytes.ratio(2, 3)?,
        },
        scratch_workspaces: scratch_workspaces(bytes)?,
        scratchpads: scratchpads(bytes)?,
    })
}

fn window_command(bytes: Bytes) -> Result<WindowCommand> {
    use WindowCommand as Do;
    Ok(match bytes.int_in_range(0..=17)? {
        0..=2 => Do::Move {
            direction: direction(bytes)?,
            whole_group: bytes.arbitrary()?,
        },
        3 => Do::MoveToEdge {
            last: bytes.arbitrary()?,
        },
        4 | 5 => Do::Join,
        6 => Do::Expel,
        7 => Do::Width(change(bytes)?),
        8 => Do::CycleWidth {
            forward: bytes.arbitrary()?,
        },
        9 => Do::ToggleFullWidth,
        10 => Do::FillWidth,
        11 => Do::Height(change(bytes)?),
        12 => Do::CycleHeight {
            forward: bytes.arbitrary()?,
        },
        13 => Do::ResetHeight,
        14 => *bytes.choose(&[Do::Center, Do::CenterVisible])?,
        15 => Do::ToggleTabbed,
        16 => Do::Promote,
        _ => Do::MasterCount(*bytes.choose(&[1, -1, i32::MAX, i32::MIN])?),
    })
}

const PARTS: [Part; 8] = [
    Part::Left,
    Part::Right,
    Part::Upper,
    Part::Lower,
    Part::UpperLeft,
    Part::UpperRight,
    Part::LowerLeft,
    Part::LowerRight,
];

fn float_command(bytes: Bytes) -> Result<FloatCommand> {
    let by = Point {
        x: number(bytes)?,
        y: number(bytes)?,
    };
    let grips = [Grip::None, Grip::Start, Grip::End];
    Ok(match bytes.int_in_range(0..=9)? {
        7 => FloatCommand::Snap(*bytes.choose(&PARTS)?),
        8 => FloatCommand::Push(direction(bytes)?),
        9 => FloatCommand::StretchToEdge(direction(bytes)?),
        0 | 1 => FloatCommand::Set(switch(bytes)?),
        2 => FloatCommand::Place(spot(bytes)?),
        3 => FloatCommand::MoveBy(by),
        4 => FloatCommand::ResizeBy {
            x: *bytes.choose(&grips)?,
            y: *bytes.choose(&grips)?,
            by,
        },
        5 => FloatCommand::Raise,
        _ => FloatCommand::Lower,
    })
}

impl Desk {
    fn some_window(&self, bytes: Bytes) -> Result<Option<WindowId>> {
        if self.windows.is_empty() || bytes.ratio(1, 2)? {
            return Ok(None);
        }
        bytes.choose_iter(self.windows.iter().copied()).map(Some)
    }

    fn some_output(&self, bytes: Bytes) -> Result<Option<OutputId>> {
        let outputs: Vec<_> = self.state.outputs().map(|(id, _)| id).collect();
        if outputs.is_empty() {
            return Ok(None);
        }
        bytes.choose(&outputs).copied().map(Some)
    }

    fn output_reference(&self, bytes: Bytes) -> Result<OutputRef> {
        Ok(
            match (bytes.int_in_range(0..=4)?, self.some_output(bytes)?) {
                (0, _) => OutputRef::Next,
                (1, _) => OutputRef::Identity(identity(bytes)?),
                (2, Some(output)) => OutputRef::Id(output),
                (3, _) => OutputRef::Active,
                _ => OutputRef::Toward(direction(bytes)?),
            },
        )
    }

    fn workspace_reference(&self, bytes: Bytes) -> Result<WorkspaceRef> {
        Ok(match bytes.int_in_range(0..=10)? {
            0 => WorkspaceRef::Current,
            1 => WorkspaceRef::Next,
            2 => WorkspaceRef::Previous,
            3 => WorkspaceRef::Last,
            4 => WorkspaceRef::Name(name(bytes)?),
            5 | 6 => WorkspaceRef::On(self.output_reference(bytes)?),
            _ => WorkspaceRef::Number(bytes.int_in_range(0..=9)?),
        })
    }

    fn input(&self, bytes: Bytes) -> Result<Input> {
        let window = self.some_window(bytes)?;
        let output = self.some_output(bytes)?;
        if self.state.drag().is_some() && bytes.ratio(1, 2)? {
            return Ok(match bytes.int_in_range(0..=4)? {
                0 => Input::DragEnded,
                1 => Input::DragHandled(*bytes.choose(&[
                    Handling::Usual,
                    Handling::Free,
                    Handling::Switch,
                ])?),
                _ => Input::DragMoved(point(bytes)?),
            });
        }
        Ok(match (bytes.int_in_range(0..=59)?, output, window) {
            (0 | 1, ..) => {
                let identity = identity(bytes)?;
                Input::OutputAdded(NewOutput {
                    is_virtual: identity.0 == "V",
                    identity,
                    other_names: other_names(bytes)?,
                    area: area(bytes)?,
                })
            }
            (2, Some(output), _) => Input::OutputRemoved(output),
            (3, Some(output), _) => {
                let area = area(bytes)?;
                Input::OutputChanged {
                    output,
                    area,
                    usable: area.shrink(bytes.int_in_range(0..=40)?),
                }
            }
            (59, Some(output), _) => Input::OutputRenamed {
                output,
                other_names: other_names(bytes)?,
            },
            (4, ..) => Input::Configured(settings(bytes)?),
            (5..=9, ..) => Input::WindowOpened(NewWindow {
                workspace: maybe(bytes, |bytes| self.workspace_reference(bytes))?
                    .unwrap_or(WorkspaceRef::Current),
                select: bytes.ratio(2, 3)?,
                parent: maybe(bytes, |bytes| self.some_window(bytes))?.flatten(),
                is_modal: bytes.ratio(1, 3)?,
                accepts_focus: bytes.ratio(5, 6)?,
                limits: limits(bytes)?,
                size: maybe(bytes, size)?,
                app: maybe(bytes, |bytes| Ok(bytes.choose(&["a", "b"])?.to_string()))?,
                pointer: maybe(bytes, point)?,
                floating: maybe(bytes, |bytes| bytes.arbitrary())?,
                spot: maybe(bytes, spot)?,
                is_maximized: bytes.ratio(1, 20)?,
                is_fullscreen: bytes.ratio(1, 20)?,
                ..NewWindow::default()
            }),
            (10..=14, _, Some(window)) => Input::WindowClosed(window),
            (15, _, Some(window)) => Input::WindowLimited {
                window,
                limits: limits(bytes)?,
            },
            (16 | 17, _, Some(window)) => Input::WindowSized {
                window,
                size: size(bytes)?,
            },
            (18, _, Some(window)) => Input::WindowOwned {
                window,
                parent: self.some_window(bytes)?,
                is_modal: bytes.arbitrary()?,
            },
            (19, _, Some(window)) => Input::WindowUrgent(window),
            (20, _, Some(window)) => self.drag_of(bytes, window)?,
            (21 | 22, Some(output), _) => Input::Pointer {
                output,
                window,
                is_pressed: bytes.arbitrary()?,
            },
            (23, ..) => Input::ScratchpadStarted {
                name: name(bytes)?,
                number: bytes.int_in_range(0..=9)?,
                window,
                select: bytes.arbitrary()?,
            },
            _ => by_user(self.action(bytes, window)?),
        })
    }

    /// The start of a drag at some point of a window.
    fn drag_of(&self, bytes: Bytes, window: WindowId) -> Result<Input> {
        let plan = self.plan(self.window(window).at);
        let rect = plan.placement(window).map(|placement| placement.rect);
        let rect = rect.unwrap_or_default();
        let share = |bytes: Bytes, length: i32| -> Result<i32> {
            Ok(length / 16 * bytes.int_in_range(0..=15)?)
        };
        let grips = [Grip::None, Grip::Start, Grip::End];
        Ok(Input::DragStarted {
            window,
            kind: match bytes.int_in_range(0..=3)? {
                0 | 1 => DragKind::Move,
                2 => DragKind::Resize(None),
                _ => DragKind::Resize(Some([*bytes.choose(&grips)?, *bytes.choose(&grips)?])),
            },
            at: Point {
                x: rect.left() + share(bytes, rect.width())?,
                y: rect.top() + share(bytes, rect.height())?,
            },
        })
    }

    /// Drags a window on a copy, once back to where the drag began and once to
    /// some other place.
    fn drag(&mut self, bytes: Bytes) -> Result<()> {
        let Some(window) = self.state.focused_window() else {
            return Ok(());
        };
        let start = self.drag_of(bytes, window)?;
        let Input::DragStarted { at, .. } = start else {
            return Ok(());
        };
        let mut still = self.state.clone();
        if still.apply(start).is_err() {
            return Ok(());
        }
        let mut moved = still.clone();
        let mut tell = |input: Input| {
            let result = moved.apply(input.clone());
            assert!(result.is_ok(), "{input:?} {result:?}");
            moved.clone()
        };
        let goal = point(bytes)?;
        tell(Input::DragMoved(point(bytes)?));
        let there = tell(Input::DragMoved(goal));
        tell(Input::DragMoved(at));
        let back = tell(Input::DragEnded);
        still.apply(Input::DragEnded).expect("a window is dragged");
        let mut outputs = self.state.outputs();
        let below = outputs.find(|(_, output)| output.area.contains(at));
        let home = self.window(window).at;
        if below.is_none_or(|(_, output)| output.front() == Some(home)) {
            assert_same(&back, &still);
            *self.undone.entry("drag").or_default() += 1;
        }
        self.drop_there(window, goal, &there);
        Ok(())
    }

    /// Checks where a window is after it was dropped, or resized.
    fn drop_there(&self, window: WindowId, goal: Point, there: &State) {
        let mut after = there.clone();
        after.apply(Input::DragEnded).expect("a window is dragged");
        let taken = after.window(window).expect("the window is open");
        let place = |state: &State| {
            let at = state.window(window).expect("the window is open").at;
            plan(state, at).placement(window).map(|it| it.rect)
        };
        let is_within = |rect: Rect, area: Rect| {
            rect.common(area) == i64::from(rect.width()) * i64::from(rect.height())
        };
        let mut outputs = after.outputs();
        let output = outputs.find(|(_, output)| output.area.contains(goal));
        if let (Some(hand), Some((_, output))) = (there.in_hand(), output) {
            assert_eq!(output.front(), Some(taken.at), "it is somewhere else");
            let dropped = place(&after).map(Rect::size) == Some(hand.rect.size());
            let lands = there.landing().is_some();
            if dropped && !lands && is_within(hand.rect, output.usable) {
                assert_eq!(place(&after), Some(hand.rect), "it left the pointer");
            }
        }
        let drag = there.drag().expect("a window is dragged");
        let grips = drag
            .grips
            .filter(|_| taken.is_floating && taken.size.is_none());
        let output = self.state.workspace(taken.at).and_then(|it| it.output);
        let output = output.and_then(|output| self.state.output(output));
        let places = place(&self.state).zip(place(there));
        if let (Some([x, _]), Some(output), Some((old, new))) = (grips, output, places)
            && is_within(old, output.usable)
            && is_within(new, output.usable)
            && is_within(expected(old, new, x), output.usable)
        {
            assert!(
                x == Grip::Start || new.left() == old.left(),
                "{old:?} {new:?} {drag:?}"
            );
            assert!(
                x == Grip::End || new.right() == old.right(),
                "{old:?} {new:?} {drag:?}"
            );
        }
    }

    fn action(&self, bytes: Bytes, window: Option<WindowId>) -> Result<Action> {
        let workspace = self.workspace_reference(bytes)?;
        Ok(match bytes.int_in_range(0..=35)? {
            0..=3 => Action::ShowWorkspace(workspace),
            33..=35 => Action::ShowScratchWorkspace {
                name: name(bytes)?,
                switch: switch(bytes)?,
            },
            4 | 5 => Action::SendToWorkspace {
                window,
                whole_group: bytes.arbitrary()?,
                workspace,
                follow: bytes.arbitrary()?,
            },
            6 => Action::ReorderWorkspace {
                workspace,
                forward: bytes.arbitrary()?,
            },
            7 => Action::SendWorkspaceToOutput {
                workspace,
                output: self.output_reference(bytes)?,
            },
            8 => Action::RenameWorkspace {
                workspace,
                name: maybe(bytes, name)?,
            },
            9 => Action::ToggleKeepWorkspace(workspace),
            10 | 11 => Action::Focus {
                step: match bytes.int_in_range(0..=5)? {
                    0 => Step::First,
                    1 => Step::Last,
                    _ => Step::Toward(direction(bytes)?),
                },
                across_outputs: bytes.arbitrary()?,
            },
            12 => Action::FocusOtherLayer,
            13 | 14 => Action::FocusWindow(match (window, bytes.arbitrary()?) {
                (Some(window), _) => WindowRef::Id(window),
                (None, true) => WindowRef::Last,
                (None, false) => WindowRef::Urgent,
            }),
            15..=18 => Action::ChangeWindow {
                window,
                command: window_command(bytes)?,
            },
            19 => Action::MoveView {
                workspace,
                change: match bytes.int_in_range(0..=2)? {
                    0 => ViewChange::Hold,
                    1 => ViewChange::By(number(bytes)?),
                    _ => ViewChange::Release {
                        cancel: bytes.arbitrary()?,
                    },
                },
            },
            20 => Action::MoveBoundary {
                workspace,
                index: bytes.int_in_range(0..=5)?,
                by: number(bytes)?,
            },
            21 => Action::SetLayout {
                workspace,
                layout: *bytes.choose(&LayoutKind::ALL)?,
            },
            22..=24 => Action::Float {
                window,
                command: float_command(bytes)?,
            },
            25..=27 => Action::SetState {
                window,
                state: *bytes.choose(&[
                    WindowState::Maximized,
                    WindowState::Fullscreen,
                    WindowState::Minimized,
                ])?,
                switch: switch(bytes)?,
            },
            28 | 29 => Action::Pin {
                window,
                to: match bytes.int_in_range(0..=4)? {
                    0 => None,
                    1 => Some(PinTo::Output),
                    2 | 3 => Some(PinTo::Everywhere),
                    _ => Some(PinTo::Workspaces(vec![workspace, WorkspaceRef::Current])),
                },
            },
            30 => Action::PutInScratchpad {
                window,
                name: maybe(bytes, name)?,
            },
            _ => Action::ShowScratchpad {
                name: name(bytes)?,
                switch: switch(bytes)?,
            },
        })
    }
}
