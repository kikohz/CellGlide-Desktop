//! The destination map's globe, after the Windows one (windows/CellGlide.App/Assets/Map/globe.js),
//! which ports the Mac's `GlobeRenderer` and COBE 2.0.1 (MIT, Shu Ding; in the third-party
//! licences). Every number is the Mac's.
//!
//! iced has no fragment shader everywhere it runs (tiny-skia draws without a GPU), so the earth is
//! drawn in two parts. The shaded sphere and its glow don't turn: they are an image, worked out
//! once per size and theme with COBE's formulas. The land is COBE's dots, the points of its
//! Fibonacci lattice that fall on land, turned and placed every frame. The ocean's dots (COBE's
//! base brightness, 2 %) are left out: they barely show. Arcs, markers and the flowing data are
//! placed as globe.js places them.
//!
//! The page keeps where the globe faces ([`Spin`]); the globe only draws it and reports drags.

use cg_tools::map::{GlobeData, GlobeExit, GlobePlace};
use iced::widget::canvas::{self, Canvas, Event, Frame, Path, Stroke};
use iced::widget::{image, stack};
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Size, Theme, mouse};
use std::cell::RefCell;
use std::f64::consts::PI;
use std::sync::OnceLock;
use std::time::Instant;

const ARC_HEIGHT: f64 = 0.28;
const ELEVATION: f64 = 0.02;
/// How large the globe is drawn: COBE's 1 leaves a wide margin for the glow.
const SCALE: f64 = 1.1;
/// The sphere's radius in COBE's units.
const RADIUS: f64 = 0.8;
const BLUE: [f32; 3] = [0.25, 0.55, 1.0];
const GREEN: [f32; 3] = [0.3, 0.85, 0.5];
/// While a row is highlighted: its arc this much wider, everything else this faint.
const HIGHLIGHT_WIDTH: f32 = 1.6;
const DIMMED: f32 = 0.35;
/// Dots on the sphere.
const SAMPLES: u32 = 16_000;
/// The sphere image's pixels per point, so it stays sharp on a doubled display.
const IMAGE_SCALE: f32 = 2.0;
/// The land map: 256 × 128 bits, north at the top (scripts/gen-globe-land.py).
const LAND: &[u8; 4096] = include_bytes!("../../assets/globe-land.bin");
const LAND_WIDTH: usize = 256;
const LAND_HEIGHT: usize = 128;

/// COBE's look in each theme: light dots on a dark sphere, or grey dots on a pale one.
struct Look {
    base: [f64; 3],
    glow: [f64; 3],
    /// Map brightness, diffuse, dark, opacity.
    shading: [f64; 4],
    light: bool,
}

const DARK: Look = Look {
    base: [0.22, 0.22, 0.26],
    glow: [0.14, 0.16, 0.22],
    shading: [5.0, 1.2, 1.0, 1.0],
    light: false,
};

const LIGHT: Look = Look {
    base: [1.0, 1.0, 1.0],
    glow: [0.8, 0.8, 0.83],
    shading: [0.6, 1.2, 0.0, 1.0],
    light: true,
};

fn look(dark: bool) -> &'static Look {
    if dark { &DARK } else { &LIGHT }
}

// ---- Where the globe faces (GlobeRenderer's state) ----

/// What the globe last turned to on its own; once the user drags it or picks a place, it stays
/// where they put it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Facing {
    Nothing,
    Place,
    PhoneExit,
    User,
}

/// A drag under way: the angles it started from and where, and the angles now.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    from: Point,
    start_phi: f64,
    start_theta: f64,
    phi: f64,
    theta: f64,
}

/// Where the globe faces. Left alone it sways around `base` from `started`, so the exit and its
/// arcs stay in front.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spin {
    base: f64,
    theta: f64,
    started: Instant,
    drag: Option<Drag>,
    facing: Facing,
}

impl Spin {
    pub fn new(now: Instant) -> Spin {
        Spin {
            base: 0.0,
            theta: 0.25,
            started: now,
            drag: None,
            facing: Facing::Nothing,
        }
    }

    /// The angles to draw at `now`: phi (around the axis) and theta (tilt).
    pub fn angles(&self, now: Instant) -> (f64, f64) {
        match self.drag {
            Some(drag) => (drag.phi, drag.theta),
            None => {
                let elapsed = now.saturating_duration_since(self.started).as_secs_f64();
                (self.base + 0.32 * (elapsed / 4.2).sin(), self.theta)
            }
        }
    }

    /// New data: face the phone's exit once it is known; until then, the busiest place.
    pub fn follow(&mut self, data: &GlobeData, now: Instant) {
        if self.facing == Facing::User {
            return;
        }
        if let Some(exit) = phone_exit(&data.exits) {
            if self.facing != Facing::PhoneExit {
                self.facing = Facing::PhoneExit;
                self.turn(exit.lat, exit.lon, now);
            }
        } else if self.facing == Facing::Nothing
            && let Some(place) = data.places.first()
        {
            self.facing = Facing::Place;
            self.turn(place.lat, place.lon, now);
        }
    }

    /// A row was clicked: the globe turns to that place and stays there.
    pub fn focus(&mut self, place: &GlobePlace, now: Instant) {
        self.facing = Facing::User;
        self.turn(place.lat, place.lon, now);
    }

    fn turn(&mut self, lat: f64, lon: f64, now: Instant) {
        self.base = -lon.to_radians() - PI / 2.0;
        self.theta = lat.to_radians() * 0.6;
        self.started = now;
    }

    /// The pointer went down on the globe at `at` (window coordinates).
    pub fn press(&mut self, at: Point, now: Instant) {
        let (phi, theta) = self.angles(now);
        self.drag = Some(Drag {
            from: at,
            start_phi: phi,
            start_theta: theta,
            phi,
            theta,
        });
        self.facing = Facing::User;
    }

    /// The pointer moved while down: the globe follows it.
    pub fn drag_to(&mut self, at: Point) {
        if let Some(drag) = &mut self.drag {
            drag.phi = drag.start_phi + f64::from(at.x - drag.from.x) / 180.0;
            drag.theta =
                (drag.start_theta + f64::from(at.y - drag.from.y) / 260.0).clamp(-1.0, 1.0);
        }
    }

    /// The pointer came up: the globe sways from where it was left.
    pub fn release(&mut self, now: Instant) {
        if let Some(drag) = self.drag.take() {
            self.base = drag.phi;
            self.theta = drag.theta;
            self.started = now;
        }
    }
}

// ---- Geometry, as COBE computes it ----

type Vec3 = [f64; 3];

/// A latitude and longitude on the unit sphere, in COBE's axes.
fn point(lat: f64, lon: f64) -> Vec3 {
    let r = lat.to_radians();
    let a = lon.to_radians() - PI;
    let o = r.cos();
    [-o * a.cos(), r.sin(), o * a.sin()]
}

/// COBE's rotation applied to `p`: x and y on the screen (y up), z towards the viewer.
fn rotate(p: Vec3, phi: f64, theta: f64) -> Vec3 {
    let (c, e) = (theta.cos(), theta.sin());
    let (d, f) = (phi.cos(), phi.sin());
    [
        d * p[0] + f * p[2],
        f * e * p[0] + c * p[1] - d * e * p[2],
        -f * c * p[0] + e * p[1] + d * c * p[2],
    ]
}

/// Hidden behind the sphere (rotated, before scaling).
fn hidden(r: Vec3) -> bool {
    r[2] < 0.0 && r[0].hypot(r[1]) < RADIUS
}

/// The point on the arc from `from` to `to` at `t`, lifted like COBE's arcs.
fn arc_point(from: Vec3, to: Vec3, t: f64) -> Vec3 {
    let sum = [from[0] + to[0], from[1] + to[1], from[2] + to[2]];
    let length = (sum[0] * sum[0] + sum[1] * sum[1] + sum[2] * sum[2]).sqrt();
    let lift = RADIUS + ARC_HEIGHT + ELEVATION;
    let middle = if length > 1e-3 {
        sum.map(|v| v / length * lift)
    } else {
        [0.0, lift, 0.0]
    };
    let (b, ground) = (1.0 - t, RADIUS + ELEVATION);
    std::array::from_fn(|i| {
        b * b * from[i] * ground + 2.0 * b * t * middle[i] + t * t * to[i] * ground
    })
}

/// The phone's exit, if its region is known.
fn phone_exit(exits: &[GlobeExit]) -> Option<&GlobeExit> {
    exits.iter().find(|e| e.kind == "phone")
}

/// FNV-1a (32-bit) of a string's UTF-8 bytes, as the Mac hashes a place's id.
fn fnv1a(text: &str) -> u32 {
    text.bytes().fold(2_166_136_261u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
    })
}

/// Where a place is drawn. Locations are only as fine as a state or province, so a place in its
/// exit's own region would sit right under the exit with an arc of no length; it's drawn a short
/// way off instead, each such place in its own direction, so its arc and data show.
fn shown(place: &GlobePlace, exits: &[GlobeExit]) -> (f64, f64) {
    let Some(exit) = phone_exit(exits).or(exits.first()) else {
        return (place.lat, place.lon);
    };
    if (place.lat - exit.lat).abs() >= 1.5 || (place.lon - exit.lon).abs() >= 1.5 {
        return (place.lat, place.lon);
    }
    let angle = f64::from(fnv1a(&place.id) % 360).to_radians();
    let distance = 7.0;
    let lat = (exit.lat + distance * angle.sin()).clamp(-85.0, 85.0);
    let lon = exit.lon + distance * angle.cos() / lat.to_radians().cos().max(0.2);
    (lat, lon)
}

/// How busy a direction is, 0…1, on an absolute scale: a few hundred bytes a second
/// (keep-alives) barely moves, a megabyte a second or more runs at full speed.
fn intensity(rate: f64) -> f64 {
    if rate.is_nan() || rate <= 0.0 {
        return 0.0;
    }
    ((rate.log10() - 2.5) / 3.5).clamp(0.0, 1.0)
}

/// Whether COBE's map has land where a dot (a unit vector) is.
fn on_land(d: Vec3) -> bool {
    let lat = d[1].clamp(-1.0, 1.0).asin();
    let mut lon = (-d[0] / lat.cos()).clamp(-1.0, 1.0).acos();
    if d[2] < 0.0 {
        lon = -lon;
    }
    // Nearest and repeating, as the texture is sampled.
    let u = (lon * 0.5 / PI).rem_euclid(1.0);
    let v = (-(lat / PI + 0.5)).rem_euclid(1.0);
    let x = ((u * LAND_WIDTH as f64) as usize).min(LAND_WIDTH - 1);
    let y = ((v * LAND_HEIGHT as f64) as usize).min(LAND_HEIGHT - 1);
    LAND[y * LAND_WIDTH / 8 + x / 8] >> (7 - x % 8) & 1 == 1
}

/// The lattice's dots that fall on land, worked out once.
fn land_dots() -> &'static [Vec3] {
    static DOTS: OnceLock<Vec<Vec3>> = OnceLock::new();
    DOTS.get_or_init(|| {
        let golden = (5f64.sqrt() - 1.0) / 2.0;
        let k = f64::from(SAMPLES);
        (0..=SAMPLES)
            .map(|j| {
                let j = f64::from(j);
                let l = (j * golden).fract() * 2.0 * PI;
                let i = 1.0 - 2.0 * j / k;
                let m = (1.0 - i * i).max(0.0).sqrt();
                // COBE's point, swizzled .xzy.
                [l.cos() * m, i, l.sin() * m]
            })
            .filter(|&d| on_land(d))
            .collect()
    })
}

// ---- The sphere and its glow, which don't turn ----

fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// COBE's colour at `b` (screen, scaled out, y up) with no dot there: straight RGBA.
fn sphere_sample(b: [f64; 2], look: &Look) -> [f64; 4] {
    let a = b[0] * b[0] + b[1] * b[1];
    if a <= RADIUS * RADIUS {
        let i = (RADIUS * RADIUS - a).sqrt() / RADIUS;
        let rim = (1.0 - i).powi(4);
        // q, the dot's brightness, is 0 away from the dots.
        let shade = (1.0 - look.shading[2]) * i.powf(0.4);
        let colour: [f64; 3] = std::array::from_fn(|c| {
            (look.base[c] * (shade + 0.1) + rim * look.glow[c]) * (1.0 + look.shading[3]) * 0.5
        });
        return [colour[0], colour[1], colour[2], 1.0];
    }
    let r = (0.2 / (a - RADIUS * RADIUS)).sqrt();
    let f = smoothstep(0.5, 1.0, r / (r + 1.0));
    if look.light {
        // COBE's glow is premultiplied, which darkens a light background into a grey ring.
        [look.glow[0], look.glow[1], look.glow[2], f * 0.5]
    } else {
        // Blended as COBE blends it (source alpha): f·glow·f over the background.
        [f * look.glow[0], f * look.glow[1], f * look.glow[2], f]
    }
}

/// The sphere and its glow as `side` × `side` RGBA pixels, four samples a pixel.
fn sphere_pixels(side: u32, look: &Look) -> Vec<u8> {
    let n = f64::from(side);
    let mut pixels = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let mut sum = [0.0; 4];
            for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let b = [
                    ((f64::from(x) + dx) / n * 2.0 - 1.0) / SCALE,
                    (1.0 - (f64::from(y) + dy) / n * 2.0) / SCALE,
                ];
                let s = sphere_sample(b, look);
                // Averaged premultiplied.
                for c in 0..3 {
                    sum[c] += s[c].clamp(0.0, 1.0) * s[3];
                }
                sum[3] += s[3];
            }
            let alpha = sum[3] / 4.0;
            for c in 0..3 {
                let straight = if sum[3] > 0.0 { sum[c] / sum[3] } else { 0.0 };
                pixels.push((straight.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
            pixels.push((alpha.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    pixels
}

/// A dot's colour at the centre, where `i` is how squarely it faces the viewer.
fn dot_color(i: f64, look: &Look) -> Color {
    let q = i.powf(look.shading[1]) * look.shading[0];
    let rim = (1.0 - i).powi(4);
    let shade = (1.0 - look.shading[2]) * (1.0 - q) * i.powf(0.4) + look.shading[2] * q;
    let c: [f64; 3] = std::array::from_fn(|c| {
        ((look.base[c] * (shade + 0.1) + rim * look.glow[c]) * (1.0 + look.shading[3]) * 0.5)
            .clamp(0.0, 1.0)
    });
    Color::from_rgb(c[0] as f32, c[1] as f32, c[2] as f32)
}

// ---- The widget ----

/// What a drag on the globe tells the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DragMsg {
    /// Window coordinates.
    Press(Point),
    Move(Point),
    Release,
}

/// One frame of the globe.
pub struct Globe<'a> {
    pub data: &'a GlobeData,
    /// The hovered row's place: its arc forward, the rest faint.
    pub highlighted: Option<&'a str>,
    pub phi: f64,
    pub theta: f64,
    /// Seconds on a steady clock, for the flowing data.
    pub seconds: f64,
}

/// The canvas's own state: a drag in progress.
#[derive(Default)]
pub struct GlobeState {
    dragging: bool,
}

/// The sphere and its glow, under the globe's own canvas: iced draws a canvas's images after
/// its shapes, so the image needs a layer of its own to stay beneath the dots.
struct Sphere;

/// The sphere's last image, kept while the size and theme hold.
#[derive(Default)]
struct SphereState {
    image: RefCell<Option<(u32, bool, image::Handle)>>,
}

impl<M> canvas::Program<M> for Sphere {
    type State = SphereState;

    fn draw(
        &self,
        state: &SphereState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let side = bounds.width.min(bounds.height);
        if side >= 1.0 {
            let dark = theme.extended_palette().is_dark;
            let origin = Point::new((bounds.width - side) / 2.0, (bounds.height - side) / 2.0);
            let pixels = (side * IMAGE_SCALE).round() as u32;
            let mut image = state.image.borrow_mut();
            if !matches!(&*image, Some((s, d, _)) if *s == pixels && *d == dark) {
                let rgba = sphere_pixels(pixels, look(dark));
                *image = Some((pixels, dark, image::Handle::from_rgba(pixels, pixels, rgba)));
            }
            if let Some((_, _, handle)) = &*image {
                frame.draw_image(Rectangle::new(origin, Size::new(side, side)), handle);
            }
        }
        vec![frame.into_geometry()]
    }
}

impl Globe<'_> {
    /// 1, or faint while another place is highlighted.
    fn emphasis(&self, place: &GlobePlace) -> f32 {
        match self.highlighted {
            None => 1.0,
            Some(id) if id == place.id => 1.0,
            Some(_) => DIMMED,
        }
    }
}

impl canvas::Program<DragMsg> for Globe<'_> {
    type State = GlobeState;

    fn update(
        &self,
        state: &mut GlobeState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<DragMsg>> {
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let at = cursor.position_over(bounds)?;
                state.dragging = true;
                Some(canvas::Action::publish(DragMsg::Press(at)).and_capture())
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.dragging => {
                Some(canvas::Action::publish(DragMsg::Move(*position)).and_capture())
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.dragging => {
                state.dragging = false;
                Some(canvas::Action::publish(DragMsg::Release).and_capture())
            }
            _ => None,
        }
    }

    fn mouse_interaction(
        &self,
        state: &GlobeState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.dragging {
            mouse::Interaction::Grabbing
        } else if cursor.is_over(bounds) {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        _state: &GlobeState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let side = bounds.width.min(bounds.height);
        if side < 1.0 {
            return vec![frame.into_geometry()];
        }
        let dark = theme.extended_palette().is_dark;
        let look = look(dark);
        let origin = Point::new((bounds.width - side) / 2.0, (bounds.height - side) / 2.0);
        let square = Rectangle::new(origin, Size::new(side, side));
        let center = square.center();
        // COBE's units to points.
        let unit = f64::from(side) / 2.0 * SCALE;
        let place =
            |x: f64, y: f64| Point::new(center.x + (x * unit) as f32, center.y - (y * unit) as f32);

        // The land's dots, facing the viewer only.
        // COBE fades a dot out over 0.008 of the sphere; this square covers about its bright half.
        let dot = ((1.3 * 0.008 * RADIUS * unit) as f32).clamp(0.8, 3.0);
        for &d in land_dots() {
            let r = rotate(d, self.phi, self.theta);
            if r[2] <= 0.0 {
                continue;
            }
            let at = place(r[0] * RADIUS, r[1] * RADIUS);
            frame.fill_rectangle(
                Point::new(at.x - dot / 2.0, at.y - dot / 2.0),
                Size::new(dot, dot),
                dot_color(r[2], look),
            );
        }

        let exit = phone_exit(&self.data.exits);
        let screen = |p: Vec3| {
            let r = rotate(p, self.phi, self.theta);
            (place(r[0], r[1]), hidden(r))
        };

        // Only places exchanging data right now get an arc; idle ones keep just a dim marker.
        if let Some(exit) = exit {
            let from = point(exit.lat, exit.lon);
            for p in self.data.places.iter().filter(|p| p.active) {
                let (lat, lon) = shown(p, &self.data.exits);
                let to = point(lat, lon);
                let hot = self.highlighted == Some(p.id.as_str());
                let path = Path::new(|b| {
                    let mut drawing = false;
                    for step in 0..=32 {
                        let (at, hidden) = screen(arc_point(from, to, f64::from(step) / 32.0));
                        if hidden {
                            drawing = false;
                        } else if drawing {
                            b.line_to(at);
                        } else {
                            b.move_to(at);
                            drawing = true;
                        }
                    }
                });
                let width = (2.0 * 0.005 * 0.6 * SCALE * f64::from(side) / 2.0) as f32
                    * if hot { HIGHLIGHT_WIDTH } else { 1.0 };
                let [r, g, b] = BLUE;
                frame.stroke(
                    &path,
                    Stroke::default()
                        .with_color(Color::from_rgba(r, g, b, self.emphasis(p)))
                        .with_width(width.max(1.0)),
                );
            }
        }

        // Markers: every place, then the exit on top.
        let ground = RADIUS + ELEVATION;
        let mut disc = |lat: f64, lon: f64, size: f64, color: Color| {
            let (at, hidden) = screen(point(lat, lon).map(|v| v * ground));
            if !hidden {
                let radius = (size * 0.5 * SCALE * f64::from(side) / 2.0) as f32;
                frame.fill(&Path::circle(at, radius), color);
            }
        };
        for p in &self.data.places {
            let k = self.emphasis(p);
            let [r, g, b] = BLUE;
            let color = match (p.active, dark) {
                (true, _) => Color::from_rgba(r, g, b, k),
                (false, true) => Color::from_rgba(r * 0.4, g * 0.4, b * 0.4, k),
                (false, false) => Color::from_rgba(r, g, b, 0.4 * k),
            };
            let (lat, lon) = shown(p, &self.data.exits);
            disc(lat, lon, 0.025 + 0.06 * p.weight, color);
        }
        if let Some(exit) = exit {
            let [r, g, b] = GREEN;
            disc(exit.lat, exit.lon, 0.07, Color::from_rgb(r, g, b));
        }

        // The data moving now, both ways along each active arc.
        if let Some(exit) = exit {
            let colour = if dark {
                [150.0 / 255.0, 200.0 / 255.0, 1.0]
            } else {
                [0.0, 122.0 / 255.0, 1.0]
            };
            let exit_point = point(exit.lat, exit.lon);
            for p in self.data.places.iter().filter(|p| p.active) {
                let (lat, lon) = shown(p, &self.data.exits);
                let target = point(lat, lon);
                let k = self.emphasis(p);
                let mut stream = |from: Vec3, to: Vec3, rate: f64, phase: f64, radius: f32| {
                    if rate.is_nan() || rate <= 0.0 {
                        return;
                    }
                    let busy = intensity(rate);
                    let period = 3.6 - 2.2 * busy;
                    let packets = 1 + (2.0 * busy).round() as u32;
                    let brightness = 0.45 + 0.55 * busy;
                    for packet in 0..packets {
                        let head = (self.seconds / period
                            + f64::from(packet) / f64::from(packets)
                            + phase)
                            .rem_euclid(1.0);
                        for tail in 0..7 {
                            let t = head - f64::from(tail) * 0.018;
                            if t < 0.0 {
                                break;
                            }
                            let (at, hidden) = screen(arc_point(from, to, t));
                            if hidden {
                                continue;
                            }
                            let alpha = ((0.95 - f64::from(tail) * 0.13) * brightness) as f32 * k;
                            let size = radius - tail as f32 * radius * 0.11;
                            frame.fill(
                                &Path::circle(at, size),
                                Color::from_rgba(colour[0], colour[1], colour[2], alpha),
                            );
                        }
                    }
                };
                stream(target, exit_point, p.download_rate, p.weight * 0.37, 2.6);
                stream(
                    exit_point,
                    target,
                    p.upload_rate,
                    p.weight * 0.61 + 0.5,
                    2.2,
                );
            }
        }

        vec![frame.into_geometry()]
    }
}

/// The globe, `side` points square, over its sphere; drags come back as [`DragMsg`].
pub fn view<'a>(globe: Globe<'a>, side: f32) -> Element<'a, DragMsg> {
    let side = Length::Fixed(side);
    stack![
        Canvas::new(Sphere).width(side).height(side),
        Canvas::new(globe).width(side).height(side),
    ]
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn exit(lat: f64, lon: f64) -> GlobeExit {
        GlobeExit {
            lat,
            lon,
            kind: "phone".into(),
        }
    }

    fn place(id: &str, lat: f64, lon: f64) -> GlobePlace {
        GlobePlace {
            id: id.into(),
            lat,
            lon,
            weight: 0.5,
            upload_rate: 0.0,
            download_rate: 1_000.0,
            active: true,
        }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn the_land_map_is_the_macs() {
        // North (the top row) is the Arctic's ice; the bottom row Antarctica.
        assert!(LAND[..32].iter().all(|&b| b == 0xFF));
        assert!(LAND[4096 - 32..].iter().all(|&b| b == 0xFF));
        // Somewhere in the Sahara (lat 23, lon 13) and the middle of the Pacific (lat 0, lon -150).
        assert!(on_land(point(23.0, 13.0)));
        assert!(!on_land(point(0.0, -150.0)));
        assert!(on_land(point(40.0, -100.0)), "North America");
        assert!(!on_land(point(-30.0, -20.0)), "the South Atlantic");
        // About a third of the dots are land (with the poles' ice).
        let share = land_dots().len() as f64 / f64::from(SAMPLES + 1);
        assert!((0.25..0.45).contains(&share), "{share}");
    }

    #[test]
    fn turning_to_a_place_brings_it_to_the_front() {
        let now = Instant::now();
        let mut spin = Spin::new(now);
        for (lat, lon) in [(37.0, -120.0), (31.2, 121.5), (-33.9, 151.2), (51.5, 0.0)] {
            spin.focus(&place("p", lat, lon), now);
            let (phi, theta) = spin.angles(now);
            let r = rotate(point(lat, lon), phi, theta);
            // In front, and close to the middle (the tilt is 0.6 of the latitude).
            assert!(r[2] > 0.0, "{lat},{lon}: {r:?}");
            assert!(r[0].abs() < 1e-9, "{lat},{lon}: {r:?}");
        }
    }

    #[test]
    fn the_globe_faces_the_exit_once_known_then_stays_where_the_user_put_it() {
        let now = Instant::now();
        let mut spin = Spin::new(now);
        let mut data = GlobeData {
            exits: Vec::new(),
            places: vec![place("a", 10.0, 20.0)],
        };
        spin.follow(&data, now);
        assert_eq!(spin.facing, Facing::Place);
        assert!(close(spin.base, -20f64.to_radians() - PI / 2.0));
        data.exits.push(exit(37.0, -120.0));
        spin.follow(&data, now);
        assert_eq!(spin.facing, Facing::PhoneExit);
        assert!(close(spin.base, 120f64.to_radians() - PI / 2.0));
        // A drag: the globe stays where it was left, and new data doesn't turn it.
        spin.press(Point::new(100.0, 100.0), now);
        spin.drag_to(Point::new(280.0, 1000.0));
        let (phi, theta) = spin.angles(now);
        assert!(close(phi, spin.base + 1.0));
        assert_eq!(theta, 1.0, "the tilt stops at 1");
        let later = now + Duration::from_secs(1);
        spin.release(later);
        assert!(spin.drag.is_none());
        assert_eq!(spin.angles(later), (phi, theta));
        data.exits[0] = exit(-33.9, 151.2);
        spin.follow(&data, later);
        assert_eq!(spin.angles(later), (phi, theta));
    }

    #[test]
    fn left_alone_the_globe_sways() {
        let now = Instant::now();
        let spin = Spin::new(now);
        let (start, _) = spin.angles(now);
        let (later, _) = spin.angles(now + Duration::from_secs_f64(4.2 * PI / 2.0));
        assert!(close(later - start, 0.32));
    }

    #[test]
    fn a_place_under_its_exit_is_drawn_a_short_way_off_the_same_way_each_time() {
        let exits = [exit(37.0, -120.0)];
        let near = place("phone|github|US-CA", 37.5, -119.5);
        let (lat, lon) = shown(&near, &exits);
        assert_eq!(shown(&near, &exits), (lat, lon));
        let off = (lat - 37.0).hypot((lon + 120.0) * lat.to_radians().cos());
        assert!((off - 7.0).abs() < 0.5, "{off}");
        let far = place("phone|github|DE", 51.0, 10.0);
        assert_eq!(shown(&far, &exits), (51.0, 10.0));
        // The Mac's hash.
        assert_eq!(fnv1a(""), 2_166_136_261);
        assert_eq!(fnv1a("a"), 0xe40c_292c);
    }

    #[test]
    fn arcs_rise_between_their_ends() {
        let (from, to) = (point(37.0, -120.0), point(51.0, 10.0));
        let ground = RADIUS + ELEVATION;
        let start = arc_point(from, to, 0.0);
        assert!(start.iter().zip(from).all(|(a, b)| close(*a, b * ground)));
        let middle = arc_point(from, to, 0.5);
        let height = middle.iter().map(|v| v * v).sum::<f64>().sqrt();
        assert!(height > ground, "{height}");
    }

    #[test]
    fn busier_directions_run_faster() {
        assert_eq!(intensity(0.0), 0.0);
        assert_eq!(intensity(f64::NAN), 0.0);
        assert_eq!(intensity(300.0), 0.0);
        assert!(intensity(10_000.0) > 0.0 && intensity(10_000.0) < 1.0);
        assert_eq!(intensity(5_000_000.0), 1.0);
    }

    #[test]
    fn the_sphere_is_opaque_and_its_glow_fades_out() {
        for look in [&DARK, &LIGHT] {
            let pixels = sphere_pixels(40, look);
            let alpha = |x: usize, y: usize| pixels[(y * 40 + x) * 4 + 3];
            assert_eq!(alpha(20, 20), 255, "the middle");
            assert_eq!(alpha(0, 0), 0, "the corner");
            // Just outside the sphere's edge (0.8 × 1.1 of the half-size), some glow.
            let edge = 20 + (20.0 * RADIUS * SCALE) as usize + 1;
            assert!(alpha(edge, 20) > 0 && alpha(edge, 20) < 255);
        }
        // Light dots on the dark sphere; grey ones on the light sphere.
        let middle_dark = dot_color(1.0, &DARK);
        assert!(middle_dark.r > 0.9);
        let middle_light = dot_color(1.0, &LIGHT);
        assert!(middle_light.r < 0.6);
    }
}
