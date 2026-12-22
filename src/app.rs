//! The table: layout, animation, input and drawing.

use crate::art::{self, ASPECT, THEMES, Theme};
use crate::game::{Card, FANS, Game, LAST_DEAL, Move, Pile, Rules, random_step};
use crate::solver::{self, Outcome};
use crate::store::{Save, Session};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Key, Painter, Pos2, Rect,
    Sense, Shadow, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2,
};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

/// Texture indices after the 52 faces.
const BACK: usize = 52;
const MARKERS: usize = 53;
const HEADER: f32 = 64.0;
const MOVE_TIME: f64 = 0.24;
const FLIP_TIME: f32 = 0.22;
/// How long the fans take to gather on the redeal spot before going out again.
const GATHER_TIME: f64 = 0.45;
const DEAL_EVERY: f64 = 0.02;
const DRAG_THRESHOLD: f32 = 5.0;
const FULL_UV: Rect = Rect { min: Pos2::ZERO, max: pos2(1.0, 1.0) };

/// The room each fan gets, in card widths.
const FAN_WIDTH: f32 = 1.9;
/// How far each card of a fan sits to the right of the one beneath it.
const FAN_STEP: f32 = 0.38;
const GAP: f32 = 0.2;

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::empty();
    for (name, family, bytes) in [
        (
            "text",
            FontFamily::Proportional,
            &include_bytes!("../assets/fonts/FiraSans-Medium.ttf")[..],
        ),
        (
            "display",
            FontFamily::Name("display".into()),
            &include_bytes!("../assets/fonts/FiraSansCondensed-SemiBold.ttf")[..],
        ),
    ] {
        fonts.font_data.insert(name.into(), egui::FontData::from_static(bytes).into());
        fonts.families.insert(family, vec![name.into()]);
    }
    fonts.families.insert(FontFamily::Monospace, vec!["text".into()]);
    ctx.set_fonts(fonts);
}

fn text(size: f32) -> FontId {
    FontId::proportional(size)
}

fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("display".into()))
}

fn clock(seconds: f64) -> String {
    let s = seconds as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct Layout {
    origin: Pos2,
    card: Vec2,
    /// Fans per row: six, or three in a tall window.
    columns: usize,
    /// From one fan to the next, across and down.
    column: f32,
    row: f32,
    width: f32,
}

impl Layout {
    fn new(area: Rect, pixels_per_point: f32) -> Self {
        let space = vec2(area.width() - 48.0, area.height() - HEADER - 24.0);
        // The redeal row, then the fans: whichever arrangement shows them larger.
        let fit = |columns: usize| {
            let rows = FANS.div_ceil(columns) as f32;
            let across = columns as f32 * FAN_WIDTH + (columns - 1) as f32 * GAP;
            let down = (rows + 1.0) * ASPECT + rows * GAP;
            ((space.x / across).min(space.y / down), columns, across, down)
        };
        let (width, columns, across, down) = [fit(6), fit(3)]
            .into_iter()
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .expect("two arrangements");
        let width = width.clamp(40.0, 200.0);
        let snap = |v: f32| (v * pixels_per_point).round() / pixels_per_point;
        let card = vec2(snap(width), snap(width * ASPECT));
        let slack = (space.y - width * down).max(0.0);
        Layout {
            origin: pos2(
                snap(area.center().x - width * across / 2.0),
                snap(area.top() + HEADER + 4.0 + slack / 3.0),
            ),
            card,
            columns,
            column: snap(width * (FAN_WIDTH + GAP)),
            row: snap(card.y + width * GAP),
            width: width * across,
        }
    }

    fn pile(&self, pile: Pile) -> Pos2 {
        match pile {
            // Lined up against the right edge, above the last fans.
            Pile::Foundation(i) => {
                let from_right = (4 - i) as f32 * self.card.x + (3 - i) as f32 * self.card.x * 0.16;
                pos2(self.origin.x + self.width - from_right, self.origin.y)
            }
            Pile::Fan(i) => {
                let (row, col) = (i / self.columns, i % self.columns);
                self.origin + vec2(col as f32 * self.column, (row + 1) as f32 * self.row)
            }
        }
    }

    /// Where the fans are gathered and shuffled.
    fn redeal_spot(&self) -> Pos2 {
        self.origin
    }

    /// Sideways gap between the cards of a fan, squeezed to fit its room.
    fn step(&self, cards: usize) -> f32 {
        let room = (FAN_WIDTH - 1.0) * self.card.x;
        (self.card.x * FAN_STEP).min(room / cards.saturating_sub(1).max(1) as f32)
    }

    fn card_pos(&self, game: &Game, pile: Pile, index: usize) -> Pos2 {
        let across = match pile {
            Pile::Fan(i) => index as f32 * self.step(game.fans[i].len()),
            Pile::Foundation(_) => 0.0,
        };
        self.pile(pile) + vec2(across, 0.0)
    }

    fn rect(&self, pos: Pos2) -> Rect {
        Rect::from_min_size(pos, self.card)
    }

    fn fan_area(&self, fan: usize) -> Rect {
        Rect::from_min_size(self.pile(Pile::Fan(fan)), vec2(self.card.x * FAN_WIDTH, self.card.y))
    }

    /// Where the deck waits before the first deal: just below the window.
    fn deck(&self) -> Pos2 {
        let rows = FANS.div_ceil(self.columns) as f32;
        pos2(self.origin.x + self.width / 2.0 - self.card.x / 2.0, self.origin.y + self.row * (rows + 2.0))
    }
}

/// Where a card is on screen right now, and where it is heading.
#[derive(Clone, Copy)]
struct View {
    pos: Pos2,
    from: Pos2,
    to: Pos2,
    start: f64,
    /// 0 = back showing, 1 = face showing, and which of them it is turning to.
    flip: f32,
    show: f32,
    lift: f32,
    shake: f64,
}

impl View {
    fn at(pos: Pos2) -> Self {
        View { pos, from: pos, to: pos, start: 0.0, flip: 0.0, show: 1.0, lift: 0.0, shake: -1.0 }
    }
    fn moving(&self, now: f64) -> bool {
        self.pos != self.to || now < self.start
    }
}

struct Drag {
    card: Card,
    grab: Vec2,
    pressed_at: Pos2,
    active: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Panel {
    NewGame,
    Won { seconds: f64, moves: usize, best: bool },
}

struct Cascade {
    start: f64,
    /// Each card's path across the table, in launch order.
    paths: Vec<(Card, Vec<Pos2>)>,
}

impl Cascade {
    const LAUNCH_EVERY: f64 = 0.11;
    const STEP: f64 = 1.0 / 60.0;
    /// Fading copies trailing behind each card, and the steps between them.
    const GHOSTS: usize = 9;
    const GHOST_GAP: usize = 3;

    fn new(layout: &Layout, area: Rect, base: u8, start: f64, mut seed: u64) -> Self {
        let mut random = |low: f32, high: f32| {
            low + (high - low) * (random_step(&mut seed) % 10_000) as f32 / 10_000.0
        };
        let floor = area.bottom() - layout.card.y;
        let size = layout.card.x;
        let mut paths = Vec::new();
        for rank in (0..13).rev().map(|order| (base + order) % 13) {
            for suit in 0..4u8 {
                let mut pos = layout.pile(Pile::Foundation(suit as usize));
                let direction = if random(0.0, 1.0) < 0.7 { -1.0 } else { 1.0 };
                let mut speed = vec2(direction * size * random(0.03, 0.08), -size * random(0.0, 0.03));
                let mut path = Vec::new();
                while pos.x > area.left() - size && pos.x < area.right() && path.len() < 400 {
                    path.push(pos);
                    speed.y += size * 0.0045;
                    pos += speed;
                    if pos.y > floor {
                        pos.y = floor;
                        speed.y *= -0.78;
                    }
                }
                paths.push((Card(suit * 13 + rank), path));
            }
        }
        Cascade { start, paths }
    }

    fn steps(&self, index: usize, now: f64) -> usize {
        let age = now - self.start - index as f64 * Self::LAUNCH_EVERY;
        if age < 0.0 { 0 } else { (age / Self::STEP) as usize + 1 }
    }

    fn finished(&self, now: f64) -> bool {
        self.paths.iter().enumerate().all(|(i, (_, path))| self.steps(i, now) > path.len() + Self::GHOSTS * Self::GHOST_GAP)
    }
}

pub struct App {
    path: Option<PathBuf>,
    save: Save,
    session: Session,
    layout: Layout,
    views: Vec<View>,
    textures: Vec<TextureHandle>,
    texture_key: (u32, u32, usize),
    layout_changed: f64,
    drag: Option<Drag>,
    last_click: (f64, Pos2),
    panel: Option<Panel>,
    /// A deal number being typed into the new game panel.
    typed: String,
    hint: Option<(Move, f64)>,
    /// A winning line from the current position, while it is still being followed.
    plan: Vec<Move>,
    /// The search for such a line, and when it started.
    search: Option<(Receiver<Outcome>, f64)>,
    toast: Option<(&'static str, f64)>,
    cascade: Option<Cascade>,
    needs_deal: bool,
    /// While the fans are being gathered for a redeal: when to deal them out.
    gathering: Option<f64>,
}

fn random_seed() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::hash::RandomState::new().build_hasher().finish()
}

fn random_deal() -> u32 {
    (random_seed() % LAST_DEAL as u64) as u32 + 1
}

fn fresh(number: u32, rules: Rules) -> Session {
    Session {
        number,
        game: Game::deal(number, rules),
        history: Vec::new(),
        seconds: 0.0,
        counted: false,
    }
}

impl App {
    pub fn new(path: Option<PathBuf>) -> Self {
        let mut save = path.as_deref().map(Save::load).unwrap_or_default();
        save.theme %= THEMES.len();
        let resumed = save.session.take().filter(|s| !s.game.is_won());
        let needs_deal = resumed.is_none();
        let session = resumed.unwrap_or_else(|| fresh(random_deal(), save.rules));
        App {
            path,
            save,
            needs_deal,
            session,
            layout: Layout::default(),
            views: Vec::new(),
            textures: Vec::new(),
            texture_key: (0, 0, 0),
            layout_changed: 0.0,
            drag: None,
            last_click: (-1.0, Pos2::ZERO),
            panel: None,
            typed: String::new(),
            hint: None,
            plan: Vec::new(),
            search: None,
            toast: None,
            cascade: None,
            gathering: None,
        }
    }

    fn theme(&self) -> &'static Theme {
        &THEMES[self.save.theme]
    }

    fn store(&mut self) {
        let Some(path) = &self.path else { return };
        self.save.session = Some(self.session.clone());
        if let Err(error) = self.save.write(path) {
            eprintln!("lucie: could not save to {}: {error}", path.display());
        }
    }

    // ---- Actions -------------------------------------------------------

    fn clear_messages(&mut self) {
        self.hint = None;
        self.toast = None;
        self.search = None;
    }

    /// Whether the player can act on the table right now.
    fn playing(&self) -> bool {
        self.panel.is_none() && self.gathering.is_none()
    }

    /// Bookkeeping shared by every move: undo, the plan, statistics and the end.
    fn record(&mut self, now: f64, before: Game, step: Move) {
        self.session.history.push(before);
        self.clear_messages();
        if self.plan.first() == Some(&step) {
            self.plan.remove(0);
        } else {
            self.plan.clear();
        }
        if !self.session.counted {
            self.session.counted = true;
            self.save.stats(self.session.game.rules).played += 1;
        }
        let game = &self.session.game;
        if game.is_won() {
            let seconds = self.session.seconds;
            let stats = self.save.stats(game.rules);
            stats.won += 1;
            stats.streak += 1;
            let best = stats.best_seconds.is_none_or(|b| (seconds as u32) < b);
            if best {
                stats.best_seconds = Some(seconds as u32);
            }
            self.panel = Some(Panel::Won { seconds, moves: self.session.history.len(), best });
            self.typed.clear();
            self.cascade = None;
        } else if !game.can_play() {
            self.toast = Some(if game.redeals_left > 0 {
                ("No useful moves left. Redeal to carry on.", now)
            } else {
                ("No useful moves left. Undo a few, or start a new game.", now)
            });
        } else if game.merci_available() && matches!(step, Move::Redeal) {
            self.toast = Some(("Last deal. You may now pull out one covered card.", now));
        }
        self.store();
    }

    fn play(&mut self, now: f64, card: Card, to: Pile) -> bool {
        let before = self.session.game.clone();
        let Some(sent_home) = self.session.game.play(card, to) else {
            return false;
        };
        self.retarget(now);
        // Cards sent home follow the move one after another.
        for (i, card) in sent_home.iter().enumerate() {
            self.views[card.0 as usize].start = now + MOVE_TIME * 0.6 + i as f64 * 0.07;
        }
        self.record(now, before, Move::Play { card, to });
        true
    }

    fn redeal(&mut self, now: f64) -> bool {
        if !self.playing() {
            return false;
        }
        let before = self.session.game.clone();
        if self.session.game.redeal().is_none() {
            return false;
        }
        self.drag = None;
        // Every card in the fans slides face down onto the redeal spot.
        let spot = self.layout.redeal_spot();
        for (i, card) in before.fans.iter().flatten().enumerate() {
            let view = &mut self.views[card.0 as usize];
            let to = spot - vec2(0.0, i as f32 * 0.25);
            *view = View { from: view.pos, to, start: now + i as f64 * 0.003, show: 0.0, ..*view };
        }
        self.gathering = Some(now + GATHER_TIME);
        self.record(now, before, Move::Redeal);
        true
    }

    fn undo(&mut self, now: f64) {
        if self.session.game.is_won() || !self.playing() {
            return;
        }
        if let Some(previous) = self.session.history.pop() {
            self.session.game = previous;
            self.plan.clear();
            self.clear_messages();
            self.retarget(now);
            self.store();
        }
    }

    fn start(&mut self, now: f64, session: Session) {
        self.session = session;
        self.panel = None;
        self.typed.clear();
        self.cascade = None;
        self.drag = None;
        self.gathering = None;
        self.plan.clear();
        self.clear_messages();
        self.deal(now);
        self.store();
    }

    /// Start the typed deal, or a random one.
    fn new_game(&mut self, now: f64) {
        if self.session.counted && !self.session.game.is_won() {
            self.save.stats(self.session.game.rules).streak = 0;
        }
        let number = self.typed_deal().unwrap_or_else(random_deal);
        self.start(now, fresh(number, self.save.rules));
    }

    /// Back to the beginning of the same deal, with the rules chosen in the
    /// panel. Under the same rules it stays one game in the statistics.
    fn restart(&mut self, now: f64) {
        let mut session = fresh(self.session.number, self.save.rules);
        let same = session.game.rules == self.session.game.rules;
        if self.session.counted && !same && !self.session.game.is_won() {
            self.save.stats(self.session.game.rules).streak = 0;
        }
        session.counted = same && self.session.counted && !self.session.game.is_won();
        self.start(now, session);
    }

    fn typed_deal(&self) -> Option<u32> {
        self.typed.parse().ok().filter(|n| (1..=LAST_DEAL).contains(n))
    }

    fn ask_hint(&mut self, ctx: &egui::Context, now: f64) {
        if self.session.game.is_won() || self.search.is_some() || !self.playing() {
            return;
        }
        if let Some(&step) = self.plan.first() {
            self.show_hint(step, now);
            return;
        }
        self.clear_messages();
        // Usually quick, but hard positions take a moment: keep the table live.
        let (sender, receiver) = channel();
        let (game, ctx) = (self.session.game.clone(), ctx.clone());
        std::thread::spawn(move || {
            // Nobody is listening any more if the player has moved on.
            let _ = sender.send(solver::solve(&game));
            ctx.request_repaint();
        });
        self.search = Some((receiver, now));
    }

    fn show_hint(&mut self, step: Move, now: f64) {
        self.hint = Some((step, now));
        if step == Move::Redeal {
            self.toast = Some(("Nothing more to do in this deal. Redeal.", now));
        }
    }

    fn poll_hint(&mut self, now: f64) -> bool {
        let Some((receiver, since)) = &self.search else { return false };
        let outcome = match receiver.try_recv() {
            Ok(outcome) => outcome,
            Err(TryRecvError::Empty) => {
                if now - since > 0.3 {
                    let started = self.toast.map_or(now, |t| t.1.max(now - 1.0));
                    self.toast = Some(("Looking for a winning line…", started));
                }
                return true;
            }
            Err(TryRecvError::Disconnected) => Outcome::Unknown,
        };
        self.clear_messages();
        match outcome {
            Outcome::Solved(plan) | Outcome::Redeal(plan) => {
                if let Some(&step) = plan.first() {
                    self.show_hint(step, now);
                }
                self.plan = plan;
            }
            // Only ever said in the last deal, where nothing is left to chance.
            Outcome::Impossible => {
                self.toast = Some(("This can no longer be won. Undo a few moves and try again.", now));
            }
            Outcome::Unknown => {
                self.toast = Some(("No winning line found. Undoing a few moves may help.", now));
            }
        }
        true
    }

    // ---- Animation -----------------------------------------------------

    fn deal(&mut self, now: f64) {
        self.views = vec![View::at(self.layout.deck()); 52];
        self.deal_out(now);
    }

    /// Send the fans out from wherever the cards are, face down, one at a
    /// time, turning each over as it lands. Any that go straight home follow.
    fn deal_out(&mut self, now: f64) {
        let (game, layout) = (&self.session.game, &self.layout);
        let mut order = 0;
        for fan in 0..FANS {
            for (i, card) in game.fans[fan].iter().enumerate() {
                let view = &mut self.views[card.0 as usize];
                let to = layout.card_pos(game, Pile::Fan(fan), i);
                let start = now + 0.05 + order as f64 * DEAL_EVERY;
                *view = View { from: view.pos, to, start, show: 1.0, ..*view };
                order += 1;
            }
        }
        let mut late = now + 0.05 + order as f64 * DEAL_EVERY + MOVE_TIME;
        for suit in 0..4 {
            for (i, card) in game.foundations[suit].iter().enumerate() {
                let view = &mut self.views[card.0 as usize];
                let to = layout.card_pos(game, Pile::Foundation(suit), i);
                if view.to != to || view.show < 1.0 {
                    *view = View { from: view.pos, to, start: late, show: 1.0, ..*view };
                    late += 0.07;
                }
            }
        }
    }

    fn snap(&mut self) {
        let game = &self.session.game;
        self.views.resize(52, View::at(Pos2::ZERO));
        self.gathering = None;
        for pile in Game::piles() {
            for (i, card) in game.cards(pile).iter().enumerate() {
                let mut view = View::at(self.layout.card_pos(game, pile, i));
                view.flip = 1.0;
                self.views[card.0 as usize] = view;
            }
        }
    }

    /// Send every card that is out of place towards where it belongs.
    fn retarget(&mut self, now: f64) {
        let game = &self.session.game;
        for pile in Game::piles() {
            for (i, card) in game.cards(pile).iter().enumerate() {
                let to = self.layout.card_pos(game, pile, i);
                let view = &mut self.views[card.0 as usize];
                if view.to != to || (view.pos != to && now >= view.start + MOVE_TIME) {
                    *view = View { from: view.pos, to, start: now, show: 1.0, ..*view };
                }
            }
        }
    }

    fn animate(&mut self, now: f64, dt: f32) -> bool {
        if self.gathering.is_some_and(|at| now >= at) {
            self.gathering = None;
            self.deal_out(now);
        }
        let mut busy = self.gathering.is_some();
        let dragged = self.drag.as_ref().filter(|d| d.active).map(|d| d.card);
        for (i, view) in self.views.iter_mut().enumerate() {
            let held = dragged == Some(Card(i as u8));
            if !held && view.pos != view.to {
                let t = ((now - view.start) / MOVE_TIME).clamp(0.0, 1.0) as f32;
                let eased = 1.0 - (1.0 - t).powi(3);
                view.pos = if t >= 1.0 { view.to } else { view.from.lerp(view.to, eased) };
                busy = true;
            }
            if view.flip != view.show && now >= view.start {
                let turn = dt / FLIP_TIME;
                view.flip += (view.show - view.flip).clamp(-turn, turn);
                busy = true;
            }
            let lift = if held { 1.0 } else { 0.0 };
            if view.lift != lift {
                view.lift += (lift - view.lift).clamp(-dt / 0.12, dt / 0.12);
                busy = true;
            }
            busy |= now < view.shake + 0.35 || now < view.start;
        }
        busy
    }

    // ---- Input ---------------------------------------------------------

    fn card_at(&self, pos: Pos2) -> Option<Card> {
        let game = &self.session.game;
        Game::piles().find_map(|pile| {
            let cards = game.cards(pile);
            (0..cards.len())
                .rev()
                .find(|&i| self.layout.rect(self.layout.card_pos(game, pile, i)).contains(pos))
                .map(|i| cards[i])
        })
    }

    /// Where a card dropped on a pile would land, for measuring the drop.
    fn landing(&self, card: Card, pile: Pile) -> Rect {
        let game = &self.session.game;
        match pile {
            // Drawing a card out to the top of its own fan: drop it past the end.
            Pile::Fan(i) if game.locate(card).0 == pile => {
                let top = game.fans[i].len() - 1;
                let pos = self.layout.card_pos(game, pile, top);
                self.layout.rect(pos + vec2(self.layout.step(top + 1), 0.0))
            }
            Pile::Fan(i) => self.layout.fan_area(i),
            Pile::Foundation(_) => self.layout.rect(self.layout.pile(pile)),
        }
    }

    /// The accepting pile that the dragged card overlaps most.
    fn drop_target(&self) -> Option<Pile> {
        let card = self.drag.as_ref().filter(|d| d.active)?.card;
        let held = self.layout.rect(self.views[card.0 as usize].pos);
        Game::piles()
            .filter(|&pile| self.session.game.can_move(card, pile))
            .map(|pile| {
                let overlap = self.landing(card, pile).intersect(held);
                (pile, overlap.width().max(0.0) * overlap.height().max(0.0))
            })
            .filter(|(_, overlap)| *overlap > 0.0)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(pile, _)| pile)
    }

    fn click(&mut self, now: f64, card: Card) {
        if let Some(to) = self.session.game.best_target(card) {
            self.play(now, card, to);
        } else {
            self.views[card.0 as usize].shake = now;
        }
    }

    fn redeal_rect(&self) -> Rect {
        self.layout.rect(self.layout.redeal_spot())
    }

    fn pointer_input(&mut self, ui: &Ui, now: f64) {
        let (pos, pressed, released, down) = ui.input(|i| {
            let p = &i.pointer;
            (p.interact_pos(), p.primary_pressed(), p.primary_released(), p.primary_down())
        });
        let Some(pos) = pos else { return };
        let on_table = pos.y > ui.max_rect().top() + HEADER;
        let under = self.card_at(pos);
        let movable = under.filter(|&c| self.session.game.is_movable(c));
        let on_spot = self.redeal_rect().contains(pos) && self.session.game.redeals_left > 0;

        if pressed && on_table {
            // A double click should not also move the card underneath.
            let repeat =
                now - self.last_click.0 < 0.3 && self.last_click.1.distance(pos) < DRAG_THRESHOLD;
            if let Some(card) = movable.filter(|_| !repeat) {
                let game = &self.session.game;
                let (pile, index) = game.locate(card);
                let grab = pos - self.layout.card_pos(game, pile, index);
                self.drag = Some(Drag { card, grab, pressed_at: pos, active: false });
            } else if let Some(card) = under.filter(|_| movable.is_none() && !repeat) {
                if matches!(self.session.game.locate(card).0, Pile::Fan(_)) {
                    self.views[card.0 as usize].shake = now;
                    self.toast = Some(("Only the top card of a fan can move.", now));
                }
            } else if on_spot && !repeat {
                self.last_click = (now, pos);
                self.redeal(now);
                return;
            }
        }

        if let Some(drag) = &mut self.drag {
            drag.active |= drag.pressed_at.distance(pos) > DRAG_THRESHOLD;
            if drag.active {
                self.views[drag.card.0 as usize].pos = pos - drag.grab;
            }
            if released || !down {
                let target = self.drop_target();
                let drag = self.drag.take().expect("checked above");
                if !drag.active {
                    self.last_click = (now, pos);
                    self.click(now, drag.card);
                } else {
                    // Glide from wherever the card was let go.
                    let view = &mut self.views[drag.card.0 as usize];
                    (view.from, view.start) = (view.pos, now);
                    if let Some(to) = target {
                        self.play(now, drag.card, to);
                    }
                }
            }
        }

        if self.drag.as_ref().is_some_and(|d| d.active) {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        } else if on_table && (movable.is_some() || on_spot) {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }

    fn keyboard(&mut self, ui: &Ui, now: f64) {
        let key = |k| ui.input(|i| i.key_pressed(k));
        if key(Key::T) {
            self.cycle_theme();
        }
        if key(Key::N) {
            self.toggle_panel();
        } else if key(Key::Escape) && self.panel == Some(Panel::NewGame) {
            self.panel = None;
        }
        if self.panel.is_some() {
            let digits = ui.input(|i| {
                let typed = i.events.iter().filter_map(|e| match e {
                    egui::Event::Text(text) => Some(text.as_str()),
                    _ => None,
                });
                typed.flat_map(|t| t.chars()).filter(char::is_ascii_digit).collect::<String>()
            });
            for digit in digits.chars() {
                self.typed.push(digit);
                if self.typed_deal().is_none() {
                    self.typed.pop(); // Out of range.
                }
            }
            if key(Key::Backspace) {
                self.typed.pop();
            }
            if key(Key::Enter) {
                self.new_game(now);
            } else if key(Key::R) {
                self.restart(now);
            } else if key(Key::L) {
                self.toggle_rules();
            }
        } else if self.drag.is_none() {
            if key(Key::Z) || key(Key::U) {
                self.undo(now);
            } else if key(Key::H) {
                self.ask_hint(ui.ctx(), now);
            } else if key(Key::D) {
                self.redeal(now);
            }
        }
    }

    fn toggle_panel(&mut self) {
        self.panel = match self.panel {
            None => Some(Panel::NewGame),
            Some(Panel::NewGame) => None,
            won => won,
        };
        self.typed.clear();
        self.drag = None;
        self.hint = None;
    }

    fn toggle_rules(&mut self) {
        self.save.rules = match self.save.rules {
            Rules::Aces => Rules::House,
            Rules::House => Rules::Aces,
        };
        self.store();
    }

    fn cycle_theme(&mut self) {
        self.save.theme = (self.save.theme + 1) % THEMES.len();
        self.store();
    }

    // ---- Frame ---------------------------------------------------------

    pub fn frame(&mut self, ui: &mut Ui) {
        let area = ui.max_rect();
        let ppp = ui.ctx().pixels_per_point();
        let (now, dt, focused) =
            ui.input(|i| (i.time, i.stable_dt.min(0.05), i.viewport().focused.unwrap_or(true)));

        let layout = Layout::new(area, ppp);
        if layout != self.layout {
            self.layout = layout;
            self.layout_changed = now;
            self.drag = None;
            self.snap();
            if std::mem::take(&mut self.needs_deal) {
                self.deal(now);
            }
        }
        self.update_textures(ui.ctx(), now, ppp);

        self.keyboard(ui, now);
        if self.playing() {
            self.pointer_input(ui, now);
        }
        if self.session.counted && self.panel.is_none() && focused {
            self.session.seconds += dt_for_clock(ui);
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }

        let mut busy = self.poll_hint(now) | self.animate(now, dt) | self.drag.is_some();
        if matches!(self.panel, Some(Panel::Won { .. })) && self.cascade.is_none() {
            if !busy {
                self.cascade = Some(Cascade::new(&self.layout, area, self.session.game.base, now, random_seed()));
            }
            busy = true;
        }

        let painter = ui.painter().clone();
        painter.rect_filled(area, 0.0, self.theme().table);
        self.draw_slots(ui, &painter);
        let cascading = self.draw_cascade(ui, &painter, now);
        if self.cascade.is_none() {
            self.draw_cards(&painter, now, ppp);
        }
        busy |= cascading | self.draw_highlights(&painter, now);
        self.draw_header(ui, &painter, now);
        busy |= self.draw_toast(&painter, area, now);
        if self.panel == Some(Panel::NewGame) || (self.cascade.is_some() && !cascading) {
            self.draw_panel(ui, &painter, area, now);
        }
        if busy {
            ui.ctx().request_repaint();
        }
    }

    fn update_textures(&mut self, ctx: &egui::Context, now: f64, ppp: f32) {
        let pixels = |v: f32| (v * ppp).round() as u32;
        let key = (pixels(self.layout.card.x), pixels(self.layout.card.y), self.save.theme);
        if key == self.texture_key {
            return;
        }
        // While the window is being resized, stretch the old images instead.
        let same_theme = key.2 == self.texture_key.2;
        if !self.textures.is_empty() && same_theme && now - self.layout_changed < 0.12 {
            ctx.request_repaint_after(Duration::from_millis(130));
            return;
        }
        self.textures = art::render_deck(self.theme(), key.0, key.1)
            .into_iter()
            .enumerate()
            .map(|(i, image)| ctx.load_texture(format!("card-{i}"), image, TextureOptions::LINEAR))
            .collect();
        self.texture_key = key;
    }

    // ---- Drawing -------------------------------------------------------

    fn radius(&self) -> CornerRadius {
        CornerRadius::same((self.layout.card.x * 0.08).round() as u8)
    }

    fn draw_slots(&self, ui: &Ui, painter: &Painter) {
        let theme = self.theme();
        for pile in Game::piles() {
            let rect = self.layout.rect(self.layout.pile(pile));
            painter.rect_filled(rect, self.radius(), theme.raised);
            if let Pile::Foundation(i) = pile {
                let id = self.textures[MARKERS + i].id();
                let tint = theme.muted.gamma_multiply(0.45);
                painter.image(id, rect, FULL_UV, tint);
                // Say which rank goes first, when it is not the ace.
                let base = self.session.game.base;
                if base != 0 {
                    let at = rect.center_top() + vec2(0.0, rect.height() * 0.2);
                    let size = display(self.layout.card.x * 0.3);
                    painter.text(at, Align2::CENTER_CENTER, art::rank_name(base), size, tint);
                }
            }
        }

        // The redeal spot, outlined like a place to put the deck.
        let game = &self.session.game;
        let rect = self.redeal_rect();
        let left = game.redeals_left;
        let hovered = left > 0
            && self.playing()
            && self.drag.is_none()
            && ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| rect.contains(p));
        if hovered {
            painter.rect_filled(rect, self.radius(), theme.raised);
        }
        let stroke = Stroke::new(self.layout.card.x * 0.022, theme.raised);
        painter.rect_stroke(rect, self.radius(), stroke, StrokeKind::Inside);
        let size = self.layout.card.x;
        let (ink, label) = if left > 0 { (theme.text, "redeals") } else { (theme.muted, "no redeals") };
        let label = if left == 1 { "redeal" } else { label };
        if left > 0 {
            let number = left.to_string();
            painter.text(rect.center() - vec2(0.0, size * 0.1), Align2::CENTER_CENTER, number, display(size * 0.5), ink);
        }
        let at = if left > 0 { rect.center() + vec2(0.0, size * 0.28) } else { rect.center() };
        painter.text(at, Align2::CENTER_CENTER, label, text((size * 0.15).max(11.0)), theme.muted);

        // What is left of the extras, beside the spot.
        let note = if game.merci_available() {
            Some(("Merci: one covered card may be pulled out", theme.text))
        } else if left > 0 {
            Some(("Click the pile, or press D, to redeal", theme.muted))
        } else {
            None
        };
        if let Some((note, color)) = note {
            let galley = painter.layout_no_wrap(note.into(), text(15.0), color);
            let at = pos2(rect.right() + size * 0.3, rect.center().y - galley.size().y / 2.0);
            let room = self.layout.pile(Pile::Foundation(0)).x - size * 0.3 - at.x;
            if galley.size().x <= room {
                painter.galley(at, galley, color);
            }
        }
    }

    fn draw_card(&self, painter: &Painter, card: Card, view: &View, now: f64, shadow: bool) {
        let mut rect = self.layout.rect(view.pos);
        let age = (now - view.shake) as f32;
        if age < 0.35 {
            let wobble = (age * 45.0).sin() * (1.0 - age / 0.35) * self.layout.card.x * 0.04;
            rect = rect.translate(vec2(wobble, 0.0));
        }
        let turn = (view.flip * std::f32::consts::PI).cos();
        rect = Rect::from_center_size(
            rect.center(),
            vec2(rect.width() * turn.abs().max(0.01), rect.height()),
        );
        if shadow {
            let k = self.layout.card.x / 160.0;
            let soft = Shadow {
                offset: [0, ((2.0 + 14.0 * view.lift) * k).round() as i8],
                blur: ((7.0 + 25.0 * view.lift) * k).round() as u8,
                spread: 0,
                color: Color32::from_black_alpha((46.0 + 24.0 * view.lift) as u8),
            };
            painter.add(soft.as_shape(rect, self.radius()));
        }
        let texture = if view.flip < 0.5 { BACK } else { card.0 as usize };
        painter.image(self.textures[texture].id(), rect, FULL_UV, Color32::WHITE);
    }

    fn draw_cards(&self, painter: &Painter, now: f64, ppp: f32) {
        let game = &self.session.game;
        let held = self.drag.as_ref().map(|d| d.card);
        // Resting cards go left to right, so fans overlap correctly. Above
        // them come cards in flight, latest departure on top, then the held card.
        let mut order: Vec<(u8, f64, Card)> = Vec::with_capacity(52);
        for pile in Game::piles() {
            let cards = game.cards(pile);
            let resting = |c: &Card| !self.views[c.0 as usize].moving(now);
            // Only the top resting card of a foundation can be seen.
            let top = match pile {
                Pile::Foundation(_) => cards.iter().rposition(resting).unwrap_or(0),
                Pile::Fan(_) => 0,
            };
            for (i, card) in cards.iter().enumerate() {
                let view = &self.views[card.0 as usize];
                if i < top && resting(card) {
                    continue;
                }
                order.push(if held == Some(*card) {
                    (2, 0.0, *card)
                } else if view.pos != view.to && now >= view.start {
                    (1, view.start, *card)
                } else {
                    (0, view.pos.x as f64, *card)
                });
            }
        }
        order.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        for (layer, _, card) in order {
            let mut view = self.views[card.0 as usize];
            if layer == 0 {
                view.pos = (view.pos.to_vec2() * ppp).round().to_pos2() / ppp;
            }
            self.draw_card(painter, card, &view, now, true);
        }
    }

    fn draw_highlights(&self, painter: &Painter, now: f64) -> bool {
        let accent = self.theme().accent;
        let outline = |rect: Rect, alpha: f32| {
            let stroke = Stroke::new(self.layout.card.x * 0.035, accent.gamma_multiply(alpha));
            painter.rect_stroke(rect, self.radius(), stroke, StrokeKind::Outside);
        };
        let game = &self.session.game;
        let top_of = |pile: Pile| {
            let last = game.cards(pile).len().saturating_sub(1);
            self.layout.rect(self.layout.card_pos(game, pile, last))
        };
        if let Some(pile) = self.drop_target() {
            // Keep the outline underneath the card being carried.
            outline(top_of(pile), 1.0);
            if let Some(card) = self.drag.as_ref().map(|d| d.card) {
                self.draw_card(painter, card, &self.views[card.0 as usize], now, false);
            }
        }
        let Some((step, since)) = self.hint else { return false };
        let age = (now - since) as f32;
        if age > 1.8 || self.drag.is_some() {
            return false;
        }
        let alpha = (age / 0.12).min(1.0) * ((1.8 - age) / 0.4).clamp(0.0, 1.0);
        match step {
            Move::Play { card, to } => {
                let (pile, index) = game.locate(card);
                outline(self.layout.rect(self.layout.card_pos(game, pile, index)), alpha);
                if to != pile {
                    outline(top_of(to), alpha);
                }
            }
            Move::Redeal => outline(self.redeal_rect(), alpha),
        }
        true
    }

    fn draw_cascade(&mut self, ui: &Ui, painter: &Painter, now: f64) -> bool {
        let Some(cascade) = &mut self.cascade else { return false };
        // Any click or key skips ahead.
        if ui.input(|i| i.pointer.any_pressed() || i.key_pressed(Key::Space) || i.key_pressed(Key::Escape)) {
            cascade.start = cascade.start.min(now - 60.0);
        }
        let size = self.layout.card;
        for suit in 0..4u8 {
            let waiting = cascade
                .paths
                .iter()
                .enumerate()
                .find(|(i, (card, _))| card.suit() == suit && cascade.steps(*i, now) == 0);
            if let Some((_, (card, path))) = waiting {
                let rect = Rect::from_min_size(path[0], size);
                let id = self.textures[card.0 as usize].id();
                painter.image(id, rect, FULL_UV, Color32::WHITE);
            }
        }
        for (i, (card, path)) in cascade.paths.iter().enumerate() {
            let id = self.textures[card.0 as usize].id();
            let steps = cascade.steps(i, now);
            // Oldest ghost first, so the card itself ends up on top.
            for ghost in (0..Cascade::GHOSTS).rev() {
                let Some(step) = steps.checked_sub(1 + ghost * Cascade::GHOST_GAP) else { continue };
                if let Some(&pos) = path.get(step) {
                    let fade = 1.0 - ghost as f32 / Cascade::GHOSTS as f32;
                    let tint = Color32::WHITE.gamma_multiply(fade * fade);
                    painter.image(id, Rect::from_min_size(pos, size), FULL_UV, tint);
                }
            }
        }
        !cascade.finished(now)
    }

    fn draw_header(&mut self, ui: &Ui, painter: &Painter, now: f64) {
        let theme = self.theme();
        let area = ui.max_rect();
        let middle = area.top() + HEADER / 2.0;
        // In line with the table, but no narrower than the header needs.
        let span = self.layout.width.max(860.0).min(area.width() - 48.0);
        let left = (area.center().x - span / 2.0).min(self.layout.origin.x);
        let right = (area.center().x + span / 2.0).max(self.layout.origin.x + self.layout.width);

        let time = clock(self.session.seconds);
        let time =
            painter.text(pos2(left, middle), Align2::LEFT_CENTER, time, display(26.0), theme.text);
        let moves = self.session.history.len();
        let label = format!("{moves} {}", if moves == 1 { "move" } else { "moves" });
        let at = pos2((time.right() + 16.0).max(left + 72.0), middle);
        let moves = painter.text(at, Align2::LEFT_CENTER, label, text(15.0), theme.muted);
        let at = pos2((moves.right() + 20.0).max(at.x + 92.0), middle);
        let label = match self.session.game.rules {
            Rules::Aces => format!("Game {}", self.session.number),
            Rules::House => {
                let base = art::rank_name(self.session.game.base);
                format!("Game {}, {}, starting at {base}", self.session.number, Rules::House.name())
            }
        };
        painter.text(at, Align2::LEFT_CENTER, label, text(15.0), theme.muted);

        let playing = self.playing();
        let mut x = right + 14.0;
        for (label, enabled) in [
            ("New game", true),
            ("Theme", true),
            ("Hint", playing),
            ("Undo", playing && !self.session.history.is_empty()),
        ] {
            let color = if enabled { theme.text } else { theme.muted.gamma_multiply(0.55) };
            let galley = painter.layout_no_wrap(label.into(), text(15.0), color);
            let size = vec2(galley.size().x + 28.0, 36.0);
            let rect = Rect::from_min_size(pos2(x - size.x, middle - 18.0), size);
            x = rect.left() - 2.0;
            let sense = if enabled { Sense::click() } else { Sense::hover() };
            let mut response = ui.interact(rect, ui.scope_id().with(label), sense);
            if enabled {
                if response.hovered() {
                    painter.rect_filled(rect, 18, theme.raised);
                }
                response = response.on_hover_cursor(CursorIcon::PointingHand);
            }
            painter.galley(rect.center() - galley.size() / 2.0, galley, color);
            if response.clicked() {
                match label {
                    "New game" => self.toggle_panel(),
                    "Theme" => self.cycle_theme(),
                    "Hint" => self.ask_hint(ui.ctx(), now),
                    _ => self.undo(now),
                }
                ui.ctx().request_repaint();
            }
        }
    }

    fn draw_toast(&self, painter: &Painter, area: Rect, now: f64) -> bool {
        let Some((message, since)) = self.toast else { return false };
        let age = (now - since) as f32;
        if age > 4.0 {
            return false;
        }
        let alpha = (age / 0.15).min(1.0) * ((4.0 - age) / 0.3).clamp(0.0, 1.0);
        let theme = self.theme();
        let color = theme.table.gamma_multiply(alpha);
        let galley = painter.layout_no_wrap(message.into(), text(16.0), color);
        let center = pos2(area.center().x, area.bottom() - 36.0);
        let rect = Rect::from_center_size(center, galley.size() + vec2(40.0, 24.0));
        painter.rect_filled(rect, 22, theme.text.gamma_multiply(alpha));
        painter.galley(rect.center() - galley.size() / 2.0, galley, color);
        true
    }

    fn draw_panel(&mut self, ui: &Ui, painter: &Painter, area: Rect, now: f64) {
        const INK: Color32 = Color32::from_rgb(0x1B, 0x2B, 0x33);
        const GREY: Color32 = Color32::from_rgb(0x5C, 0x6C, 0x74);
        const PAPER: Color32 = Color32::from_rgb(0xFB, 0xFB, 0xF7);
        const TILE: Color32 = Color32::from_rgb(0xEB, 0xEE, 0xEA);
        let Some(panel) = self.panel else { return };
        let theme = self.theme();

        painter.rect_filled(area, 0.0, Color32::from_black_alpha(110));
        let rect = Rect::from_center_size(area.center(), vec2(480.0, 392.0));
        let shadow =
            Shadow { offset: [0, 16], blur: 48, spread: 0, color: Color32::from_black_alpha(90) };
        painter.add(shadow.as_shape(rect, 16));
        painter.rect_filled(rect, 16, PAPER);

        let (title, detail) = match panel {
            Panel::NewGame if self.session.counted => {
                ("New game", "Leaving the current game counts as a loss.".to_owned())
            }
            Panel::NewGame => ("New game", "Most deals can be won.".to_owned()),
            Panel::Won { seconds, moves, best } => {
                let best = if best { ". Your fastest yet!" } else { "." };
                ("You won!", format!("Finished in {} with {moves} moves{best}", clock(seconds)))
            }
        };
        let corner = rect.min + vec2(28.0, 24.0);
        painter.text(corner, Align2::LEFT_TOP, title, display(38.0), INK);
        painter.text(corner + vec2(1.0, 52.0), Align2::LEFT_TOP, detail, text(16.0), GREY);

        let (random, random_detail) = match self.typed_deal() {
            Some(number) => (format!("Game {number}"), "Press Enter to play".to_owned()),
            None => ("Random game".to_owned(), format!("Or type 1 to {LAST_DEAL}")),
        };
        // Which rules the game started from here will use.
        let mut toggled = false;
        for (i, (rules, name)) in
            [Rules::Aces, Rules::House].map(|r| (r, r.name()))
                .into_iter()
                .enumerate()
        {
            let segment =
                Rect::from_min_size(rect.min + vec2(28.0 + i as f32 * 218.0, 108.0), vec2(206.0, 40.0));
            let selected = self.save.rules == rules;
            let sense = if selected { Sense::hover() } else { Sense::click() };
            let mut response = ui.interact(segment, ui.scope_id().with(("rules", i)), sense);
            let (fill, ink) = if selected {
                (theme.accent, theme.on_accent)
            } else if response.hovered() {
                (TILE.gamma_multiply(0.92), INK)
            } else {
                (TILE, GREY)
            };
            if !selected {
                response = response.on_hover_cursor(CursorIcon::PointingHand);
            }
            painter.rect_filled(segment, 20, fill);
            painter.text(segment.center(), Align2::CENTER_CENTER, name, text(15.0), ink);
            toggled |= response.clicked();
        }
        if toggled {
            self.toggle_rules();
        }

        let restart_detail = format!("Game {} from the start", self.session.number);
        let mut chosen = None;
        for (i, (name, line)) in
            [(random.as_str(), random_detail.as_str()), ("Restart", restart_detail.as_str())]
                .into_iter()
                .enumerate()
        {
            let size = vec2(206.0, 112.0);
            let tile = Rect::from_min_size(rect.min + vec2(28.0 + i as f32 * 218.0, 160.0), size);
            let response = ui
                .interact(tile, ui.scope_id().with(("tile", i)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let (fill, ink, grey) = if response.hovered() {
                (theme.accent, theme.on_accent, theme.on_accent)
            } else {
                (TILE, INK, GREY)
            };
            painter.rect_filled(tile, 10, fill);
            let at = tile.min + vec2(18.0, 16.0);
            painter.text(at, Align2::LEFT_TOP, name, display(26.0), ink);
            let line = painter.layout(line.to_owned(), text(15.0), grey, size.x - 36.0);
            painter.galley(at + vec2(0.0, 38.0), line, grey);
            if response.clicked() {
                chosen = Some(i);
            }
        }

        let stats = self.save.stats(self.save.rules).clone();
        let best = stats.best_seconds.map_or("–".to_owned(), |s| clock(s as f64));
        for (i, (value, label)) in [
            (format!("{} of {}", stats.won, stats.played), "won"),
            (best, "best time"),
            (stats.streak.to_string(), "win streak"),
        ]
        .into_iter()
        .enumerate()
        {
            let at = rect.min + vec2(29.0 + i as f32 * 145.0, 300.0);
            painter.text(at, Align2::LEFT_TOP, value, display(24.0), INK);
            painter.text(at + vec2(0.0, 30.0), Align2::LEFT_TOP, label, text(14.0), GREY);
        }

        let outside = panel == Panel::NewGame
            && ui.input(|i| {
                i.pointer.primary_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| !rect.contains(p) && p.y > area.top() + HEADER)
            });
        match chosen {
            Some(0) => self.new_game(now),
            Some(_) => self.restart(now),
            None if outside => self.panel = None,
            None if toggled => {}
            None => return,
        }
        ui.ctx().request_repaint();
    }
}

/// Real time since the last frame, ignoring long gaps such as a suspended PC.
fn dt_for_clock(ui: &Ui) -> f64 {
    ui.input(|i| i.unstable_dt.min(1.0) as f64)
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.frame(ui);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.store();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::REDEALS;
    use eframe::egui::{Event, Modifiers, PointerButton, RawInput};

    /// Drives the real interface with synthetic input, without a window.
    struct Player {
        ctx: egui::Context,
        app: App,
        time: f64,
    }

    impl Player {
        fn new(game: Game) -> Self {
            let mut app = App::new(None);
            app.session = Session { number: game.number, game, ..fresh(1, Rules::Aces) };
            app.needs_deal = false;
            let ctx = egui::Context::default();
            install_fonts(&ctx);
            let mut player = Player { ctx, app, time: 0.0 };
            player.wait(1.0);
            player
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 1.0 / 60.0;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 900.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let app = &mut self.app;
            let mut output = self.ctx.run_ui(input, |ui| app.frame(ui));
            output.textures_delta.clear();
        }

        fn wait(&mut self, seconds: f64) {
            for _ in 0..(seconds * 60.0) as usize {
                self.frame(vec![]);
            }
        }

        fn button(&mut self, pos: Pos2, pressed: bool) {
            let button = PointerButton::Primary;
            let modifiers = Modifiers::NONE;
            self.frame(vec![
                Event::PointerMoved(pos),
                Event::PointerButton { pos, button, pressed, modifiers },
            ]);
        }

        fn click(&mut self, pos: Pos2) {
            self.button(pos, true);
            self.button(pos, false);
        }

        fn drag(&mut self, from: Pos2, to: Pos2) {
            self.button(from, true);
            for i in 1..=10 {
                self.frame(vec![Event::PointerMoved(from.lerp(to, i as f32 / 10.0))]);
            }
            self.button(to, false);
        }

        fn key(&mut self, key: Key) {
            for pressed in [true, false] {
                self.frame(vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }]);
            }
        }

        fn text(&mut self, text: &str) {
            for c in text.chars() {
                self.frame(vec![Event::Text(c.to_string())]);
            }
        }

        /// A point on the visible left strip of a card.
        fn on(&self, card: Card) -> Pos2 {
            let (pile, index) = self.app.session.game.locate(card);
            self.app.layout.card_pos(&self.app.session.game, pile, index) + vec2(10.0, 30.0)
        }

        fn game(&self) -> &Game {
            &self.app.session.game
        }

        fn settled(&self) -> bool {
            let game = self.game();
            Game::piles().all(|pile| {
                game.cards(pile).iter().enumerate().all(|(i, c)| {
                    let view = &self.app.views[c.0 as usize];
                    view.pos == self.app.layout.card_pos(game, pile, i) && view.flip == 1.0
                })
            })
        }
    }

    fn card(suit: u8, rank: u8) -> Card {
        Card(suit * 13 + rank - 1)
    }

    /// Fan 0 is K♠ 7♥, fan 1 is 8♥, and every ace is buried.
    fn position() -> Game {
        let mut game = Game::deal(1, Rules::Aces);
        let placed = [card(0, 13), card(1, 7), card(1, 8)];
        let mut rest: Vec<Card> = (0..52).map(Card).filter(|c| !placed.contains(c)).collect();
        rest.sort_by_key(|c| c.rank());
        game.foundations = Default::default();
        game.fans = Default::default();
        game.fans[0] = vec![placed[0], placed[1]];
        game.fans[1] = vec![placed[2]];
        for (i, card) in rest.into_iter().enumerate() {
            game.fans[2 + i % 16].push(card);
        }
        assert!(game.is_valid());
        game
    }

    #[test]
    fn the_table_fits_any_window_without_overlaps() {
        for (w, h) in [(640.0, 480.0), (926.0, 1036.0), (1360.0, 900.0), (2560.0, 1080.0), (700.0, 1400.0)] {
            let area = Rect::from_min_size(Pos2::ZERO, vec2(w, h));
            let layout = Layout::new(area, 1.0);
            let mut boxes: Vec<Rect> = (0..FANS).map(|f| layout.fan_area(f)).collect();
            boxes.extend((0..4).map(|i| layout.rect(layout.pile(Pile::Foundation(i)))));
            boxes.push(layout.rect(layout.redeal_spot()));
            for (i, a) in boxes.iter().enumerate() {
                assert!(area.contains_rect(*a), "{w}×{h}: {a:?} is off the table");
                assert!(a.top() >= HEADER, "{w}×{h}: under the header");
                for b in &boxes[i + 1..] {
                    assert!(!a.intersects(*b), "{w}×{h}: {a:?} overlaps {b:?}");
                }
            }
            let tall = h > w;
            assert_eq!(layout.columns, if tall { 3 } else { 6 }, "{w}×{h}");
        }
    }

    #[test]
    fn dragging_a_card_moves_it_and_undo_restores_it() {
        let start = position();
        let mut p = Player::new(start.clone());
        p.drag(p.on(card(1, 7)), p.on(card(1, 8)) + vec2(30.0, 10.0));
        assert_eq!(p.game().fans[1], [card(1, 8), card(1, 7)]);
        p.key(Key::Z);
        assert_eq!(*p.game(), start);
        p.wait(1.0);
        assert!(p.settled());
    }

    #[test]
    fn click_sends_a_card_to_its_place_and_double_click_does_nothing_extra() {
        let mut p = Player::new(position());
        let at = p.on(card(1, 7));
        p.click(at);
        p.click(at);
        assert_eq!(p.game().fans[1], [card(1, 8), card(1, 7)]);
        assert_eq!(p.app.session.history.len(), 1);
    }

    #[test]
    fn covered_cards_stay_put_until_the_merci() {
        let start = position();
        let mut p = Player::new(start.clone());
        p.drag(p.on(card(0, 13)), p.on(card(1, 8)) + vec2(30.0, 10.0));
        assert_eq!(*p.game(), start);
        assert!(p.app.toast.is_some_and(|t| t.0.contains("top card")));

        let mut last = start;
        last.redeals_left = 0;
        let mut p = Player::new(last);
        p.click(p.on(card(0, 13)));
        assert_eq!(p.game().fans[0], [card(1, 7), card(0, 13)], "pulled to the top");
        assert!(p.game().merci_used);
        p.wait(1.0);
        assert!(p.settled());
    }

    #[test]
    fn redealing_gathers_the_fans_and_deals_them_again() {
        let mut p = Player::new(Game::deal(5, Rules::Aces));
        let spot = p.app.redeal_rect().center();
        p.click(spot);
        assert_eq!(p.game().redeals_left, REDEALS - 1);
        assert!(p.app.gathering.is_some());
        p.key(Key::Z);
        assert_eq!(p.game().redeals_left, REDEALS - 1, "no undo while the cards are in the air");
        p.wait(3.0);
        assert!(p.settled());
        p.key(Key::D);
        p.wait(3.0);
        assert_eq!(p.game().redeals_left, 0);
        assert!(p.settled());
        p.click(spot);
        assert_eq!(p.app.session.history.len(), 2, "no redeals left");
        p.key(Key::Z);
        p.wait(1.0);
        assert_eq!(p.game().redeals_left, 1);
        assert!(p.settled());
    }

    #[test]
    fn typed_number_starts_that_deal_and_abandoning_ends_the_streak() {
        let mut p = Player::new(position());
        p.app.save.stats.streak = 4;
        p.click(p.on(card(1, 7)));
        p.key(Key::N);
        p.text("6179999x");
        assert_eq!(p.app.typed, "61799", "digits beyond the last deal are ignored");
        p.key(Key::Backspace);
        p.key(Key::Backspace);
        p.key(Key::Enter);
        assert_eq!(*p.game(), Game::deal(617, Rules::Aces));
        assert!(p.app.panel.is_none());
        assert_eq!((p.app.save.stats.played, p.app.save.stats.streak), (1, 0));
        p.wait(3.0);
        assert!(p.settled());
    }

    #[test]
    fn house_rules_are_chosen_in_the_panel_and_counted_apart() {
        let mut p = Player::new(position());
        p.key(Key::N);
        p.key(Key::L);
        p.text("3614");
        p.key(Key::Enter);
        assert_eq!(*p.game(), Game::deal(3614, Rules::House));
        assert_eq!(p.app.save.rules, Rules::House, "remembered for next time");
        p.wait(3.0);
        assert!(p.settled());
        p.key(Key::D);
        p.wait(3.0);
        assert_eq!((p.app.save.house_stats.played, p.app.save.stats.played), (1, 0));
        p.app.save.house_stats.streak = 3;

        // Restarting with the other rules is a new game, and ends the streak.
        p.key(Key::N);
        p.key(Key::L);
        p.key(Key::R);
        assert_eq!(*p.game(), Game::deal(3614, Rules::Aces));
        assert_eq!(p.app.save.house_stats.streak, 0);
        assert!(!p.app.session.counted);
    }

    #[test]
    fn restart_keeps_the_deal_and_the_statistics() {
        let mut p = Player::new(Game::deal(1, Rules::Aces));
        p.key(Key::D);
        p.wait(3.0);
        p.key(Key::N);
        p.key(Key::R);
        assert_eq!(*p.game(), Game::deal(1, Rules::Aces));
        assert!(p.app.session.history.is_empty());
        p.wait(3.0);
        p.key(Key::D);
        assert_eq!(p.app.save.stats.played, 1);
    }

    #[test]
    fn following_hints_wins_the_game() {
        follow_hints(Rules::Aces);
    }

    #[test]
    fn following_hints_wins_under_the_house_rules() {
        follow_hints(Rules::House);
    }

    /// Press H and make the suggested move, over and over, until the game is won.
    fn follow_hints(rules: Rules) {
        // A deal the hints win, by way of at least one redeal.
        let number = (1..)
            .find(|&n| {
                solver::follow(&Game::deal(n, rules)).is_some_and(|line| line.contains(&Move::Redeal))
            })
            .unwrap();
        let mut p = Player::new(Game::deal(number, rules));
        p.app.save.rules = rules;
        for _ in 0..300 {
            if p.game().is_won() {
                break;
            }
            p.key(Key::H);
            while p.app.search.is_some() {
                std::thread::sleep(Duration::from_millis(1));
                p.frame(vec![]);
            }
            let (step, _) = p.app.hint.expect("the deal can be won");
            if step == Move::Redeal {
                assert!(p.app.toast.is_some_and(|t| t.0.contains("Redeal")));
            }
            let time = p.time;
            match step {
                Move::Play { card, to } => assert!(p.app.play(time, card, to)),
                Move::Redeal => assert!(p.app.redeal(time)),
            }
            p.wait(0.8);
        }
        assert!(p.game().is_won());
        p.wait(25.0);
        assert!(p.app.cascade.is_some());
        assert_eq!(p.app.save.stats(rules).won, 1);
        assert_eq!(p.app.save.stats(rules).streak, 1);
        p.key(Key::Enter);
        assert!(!p.game().is_won());
        assert_eq!(p.app.save.stats(rules).streak, 1);
        assert_eq!(p.game().rules, rules);
    }

    #[test]
    fn save_survives_a_restart_and_damage_is_set_aside() {
        let dir = std::env::temp_dir().join(format!("lucie-test-{}", std::process::id()));
        let path = dir.join("save.json");
        let mut app = App::new(Some(path.clone()));
        app.views = vec![View::at(Pos2::ZERO); 52];
        assert!(app.redeal(0.0));
        let again = App::new(Some(path.clone()));
        assert_eq!(again.session.game, app.session.game);
        assert_eq!(again.session.number, app.session.number);
        assert_eq!(again.session.history.len(), 1);
        std::fs::write(&path, "nonsense").unwrap();
        assert_eq!(App::new(Some(path.clone())).session.history.len(), 0);
        assert!(path.with_extension("json.broken").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
