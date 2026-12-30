use crate::{FrameImage, flag, num, txt};
use glam::{Vec2, Vec3, Vec3Swizzles, vec2, vec3};
use serde_json::{Value, json};
use std::{
    f32::consts::{FRAC_PI_2, TAU},
    path::Path,
    sync::mpsc::Sender,
    time::Instant,
};
#[path = "gpu.rs"]
mod gpu;
const RPM: f32 = 100. / 3.;
// Top to bottom, relative to the selected platter speed. Units are dot pitches per second.
fn strobe_rates(velocity: f32, nominal: f32) -> [f32; 4] {
    let target = [1.064, 1.033, 1., 0.967];
    let dots = [169., 174., 180., 186.];
    std::array::from_fn(|i| {
        let delta = velocity - nominal * target[i];
        if delta.abs() < 0.0001 {
            0.
        } else {
            delta * dots[i] / 60.
        }
    })
}
const HUB: Vec2 = vec2(-0.53, 0.);
const PIVOT: Vec2 = vec2(1.30, -1.1285389);
struct Scene {
    size: (i32, i32),
    cover: String,
    cover_version: u64,
    pending: String,
    eye: Vec3,
    direction: Vec2,
    keys: [f32; 3],
    strobe: [f32; 4],
    center: [f32; 3],
    values: [(&'static str, f32); 13],
}
fn arm_direction(progress: f32, arm: f32) -> Vec2 {
    let radius = 1.46 - 0.86 * progress.clamp(0., 1.);
    let a = (radius * radius - 2.30_f32.powi(2) + 2.15_f32.powi(2)) / 4.30;
    let u = (PIVOT - HUB) / 2.15;
    let tip = HUB + a * u + (radius * radius - a * a).max(0.).sqrt() * u.perp();
    let d = tip - PIVOT;
    let angle = -0.22 * (1. - arm) + d.x.atan2(d.y) * arm;
    vec2(angle.sin(), angle.cos())
}
fn ease(t: f32, a: f32, b: f32) -> f32 {
    let v = ((t - a) / (b - a)).clamp(0., 1.);
    v * v * (3. - 2. * v)
}
fn ray(eye: Vec3, p: Vec2, size: Vec2) -> Vec3 {
    let fw = (vec3(0., 0.15, 0.) - eye).normalize();
    let right = fw.cross(Vec3::Y).normalize();
    let uv = (p - size * 0.5) / size.y.min(size.x / 1.5).max(1.);
    (fw * 2.5 + right * uv.x - right.cross(fw) * uv.y).normalize()
}
fn sleeve_hit(eye: Vec3, dir: Vec3) -> bool {
    if dir.z.abs() < 1e-6 {
        return false;
    }
    let t = (-2.70 - eye.z) / dir.z;
    if t <= 0.
        || ((eye + dir * t).xy() - vec2(-0.53, 0.54))
            .abs()
            .max_element()
            > 1.
    {
        return false;
    }
    for y in [0.46, 0.32] {
        let d = (y - eye.y) / dir.y;
        let q = (eye + dir * d).xz();
        if d > 0.
            && d < t
            && if y > 0.4 {
                q.distance(HUB) < 1.67
            } else {
                q.x.abs() < 2.27 && q.y.abs() < 1.77
            }
        {
            return false;
        }
    }
    true
}
#[derive(Default)]
enum Drag {
    #[default]
    None,
    Orbit(Vec2, f32, f32),
    Pitch,
    Cue(f32, usize),
    Scratch {
        angle: f32,
        at: Instant,
        position: f32,
        resume: bool,
        moved: bool,
        identity: String,
    },
}
pub struct Deck {
    pub active: bool,
    pub full: bool,
    pub picture: Option<FrameImage>,
    pub menu: bool,
    pub pad: bool,
    pub light: bool,
    pub offset: usize,
    pub cue: Option<usize>,
    pub rpm: f32,
    pub pitch: f32,
    pub offered: Option<String>,
    worker: Option<gpu::Renderer>,
    tx: Sender<Value>,
    last: Instant,
    size: Vec2,
    yaw: f32,
    elevation: f32,
    distance: f32,
    arm: f32,
    groove: f32,
    lift: f32,
    manual: bool,
    power: bool,
    clip: f32,
    lamp: f32,
    lit: bool,
    velocity: f32,
    angle: f32,
    strobe: [f32; 4],
    keys: [f32; 3],
    drag: Drag,
    swap: Option<f32>,
    next_cover: String,
    identity: String,
    drop_time: f32,
    waiting: bool,
    last_rate: Option<(i32, bool, bool)>,
    resume_lift: bool,
}
impl Deck {
    pub fn new(tx: Sender<Value>) -> Self {
        Self {
            active: false,
            full: false,
            picture: None,
            worker: None,
            tx,
            last: Instant::now(),
            size: vec2(860., 380.),
            yaw: 0.666,
            elevation: 0.596,
            distance: 12.9,
            arm: 0.,
            groove: 0.,
            lift: 0.,
            manual: false,
            power: true,
            clip: 0.,
            lamp: 1.,
            lit: true,
            light: true,
            velocity: 0.,
            angle: 0.,
            strobe: [0.; 4],
            keys: [0.; 3],
            menu: false,
            pad: false,
            offset: 0,
            cue: None,
            rpm: RPM,
            pitch: 0.,
            drag: Drag::None,
            swap: None,
            offered: None,
            next_cover: String::new(),
            identity: String::new(),
            drop_time: 0.,
            waiting: false,
            last_rate: None,
            resume_lift: false,
        }
    }
    fn cmd(&self, op: &str, arg: Value) {
        let _ = self.tx.send(json!({"op":op,"arg":arg}));
    }
    fn rate(&mut self, speed: f32, reverse: bool, hold: bool) {
        let key = ((speed * 1000.).round() as i32, reverse, hold);
        if self.last_rate != Some(key) {
            self.cmd(
                "transport_rate",
                json!([
                    speed.clamp(0.05, 4.),
                    reverse,
                    if matches!(self.drag, Drag::Scratch { .. }) {
                        Some(hold)
                    } else {
                        None
                    }
                ]),
            );
            self.last_rate = Some(key);
        }
    }
    pub fn normal_rate(&self) -> f32 {
        self.rpm / RPM * (1. + self.pitch * 0.08)
    }
    fn restore(&mut self) {
        self.rate(self.normal_rate(), false, false)
    }
    pub fn toggle(&mut self, state: &Value) {
        self.active = !self.active;
        if self.active {
            self.last = Instant::now();
            self.worker = Some(gpu::Renderer::new());
            self.power = true;
            self.identity = txt(&state["identity"]);
            self.arm = if self.identity.is_empty() { 0. } else { 1. };
            self.last_rate = None;
            self.restore();
        } else {
            self.release(state, &Value::Null);
            self.worker = None;
            self.full = false;
            self.menu = false;
            self.pad = false;
            self.rpm = RPM;
            self.pitch = 0.;
            self.lift = 0.;
            self.manual = false;
            self.swap = None;
            if self.waiting || self.resume_lift {
                self.cmd("paused", json!(false));
            }
            self.waiting = false;
            self.resume_lift = false;
            self.cmd("transport_rate", Value::Null);
            if let Some(path) = self.offered.take() {
                self.cmd("navigate", json!(path))
            }
        }
    }
    pub fn offer(&mut self, path: String) {
        if self.swap.is_some() {
            return;
        }
        self.next_cover = crate::catalog::pictures(Path::new(&path))
            .into_iter()
            .next()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.offered = Some(path)
    }
    fn eye(&self) -> Vec3 {
        let t = self.swap.unwrap_or(-1.);
        let d = self.distance
            + (20. - self.distance).max(0.) * ease(t, 0., 0.25) * (1. - ease(t, 0.82, 1.));
        let r = d * self.elevation.cos();
        vec3(
            r * self.yaw.sin(),
            0.15 + d * self.elevation.sin(),
            r * self.yaw.cos(),
        )
    }
    fn plane(&self, p: Vec2, y: f32) -> Vec2 {
        let eye = self.eye();
        let d = ray(eye, p, self.size);
        if d.y >= 0. {
            return Vec2::splat(100.);
        }
        (eye + d * ((y - eye.y) / d.y)).xz()
    }
    pub fn rows(&self) -> usize {
        (((self.size.y - 134.) / 28.) as usize).clamp(1, 12)
    }
    pub fn tick(
        &mut self,
        album: &Value,
        state: &Value,
        w: f32,
        h: f32,
    ) -> Result<Option<FrameImage>, String> {
        if w > 1. && h > 1. {
            self.size = vec2(w, h)
        }
        let dt = self.last.elapsed().as_secs_f32().min(0.15);
        self.last = Instant::now();
        let id = txt(&state["identity"]);
        let playing = state["playback"] == "playing";
        let stopped = state["playback"] == "stopped";
        if id != self.identity {
            self.identity = id.clone();
            self.drag = Drag::None;
            self.cue = None;
            self.resume_lift = false;
            self.last_rate = None;
            self.restore();
            self.manual = false;
            self.power = true;
            self.drop_time = if self.arm < 1. { 0.8 } else { 0. };
        }
        if flag(&state["held"]) {
            self.waiting = true
        }
        if stopped {
            self.waiting = false;
            self.resume_lift = false
        }
        if playing && !matches!(self.drag, Drag::Scratch { .. } | Drag::Cue(..)) {
            self.power = true;
            self.manual = false;
        }
        let tracks = album["tracks"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        self.offset = self.offset.min(tracks.len().saturating_sub(self.rows()));
        let index = self.cue.or_else(|| {
            tracks
                .iter()
                .position(|t| Path::new(&txt(&album["path"])).join(txt(&t[0])) == Path::new(&id))
        });
        let target = if self.power
            && index.is_some()
            && (!stopped || self.cue.is_some())
            && self.swap.is_none()
        {
            1.
        } else {
            0.
        };
        if self.arm != target {
            self.clip = 0.;
            self.lift = (self.lift + dt * 4.).min(1.);
            if self.lift >= 1. {
                self.arm += (target - self.arm).clamp(-dt * 0.85, dt * 0.85);
            }
        } else {
            self.lift = (self.lift - dt * 2.5).max(0.)
        }
        self.drop_time = (self.drop_time - dt).max(0.);
        if let Some(i) = index.filter(|i| *i < tracks.len()) {
            let (total, n) = tracks
                .iter()
                .map(|t| num(&t[2]))
                .filter(|v| *v > 0.)
                .fold((0., 0.), |(s, n), v| (s + v, n + 1.));
            let fallback = if n > 0. {
                total / n
            } else {
                num(&state["duration"]).max(180.)
            };
            let length = |t: &Value| {
                let v = num(&t[2]);
                if v > 0. { v } else { fallback }
            };
            let elapsed = tracks[..i].iter().map(length).sum::<f64>()
                + if self.cue.is_some() {
                    0.
                } else {
                    num(&state["position"])
                };
            self.groove += ((elapsed / tracks.iter().map(length).sum::<f64>().max(1.)) as f32
                - self.groove)
                * (dt * 8.).min(1.);
        }
        if self.waiting
            && self.arm == target
            && self.lift == 0.
            && self.drop_time == 0.
            && !self.manual
            && self.cue.is_none()
        {
            self.waiting = false;
            self.cmd("paused", json!(false));
        }
        if let Drag::Scratch { at, .. } = self.drag {
            if at.elapsed().as_secs_f32() > 0.16 {
                self.velocity = 0.;
                self.rate(0.05, false, true);
            }
        } else {
            let rpm = if (playing || self.waiting) && self.power {
                RPM * self.normal_rate()
            } else {
                0.
            };
            self.velocity += (rpm - self.velocity) * (dt * 5.).min(1.);
            if (rpm - self.velocity).abs() < 0.0001 {
                self.velocity = rpm;
            }
            self.angle = (self.angle + self.velocity * dt * TAU / 60.).rem_euclid(TAU);
        }
        for (phase, rate) in self
            .strobe
            .iter_mut()
            .zip(strobe_rates(self.velocity, self.rpm))
        {
            *phase = (*phase + rate * dt).rem_euclid(1.);
        }
        self.keys
            .iter_mut()
            .for_each(|k| *k = (*k - dt / 0.12).max(0.));
        self.lamp += (self.lit as u8 as f32 - self.lamp) * (dt * 12.).min(1.);
        if let Some(t) = &mut self.swap {
            if self.arm == 0. {
                *t += dt / 2.6
            }
            if *t >= 1. {
                self.swap = None;
                self.angle = 0.;
                if let Some(path) = self.offered.take() {
                    self.cmd(
                        if self.power { "load_play" } else { "navigate" },
                        json!(path),
                    )
                }
            }
        }
        let t = self.swap.unwrap_or(-1.);
        let slide = ease(t, 0., 0.25);
        let raise = ease(t, 0.25, 0.40);
        let tilt = ease(t, 0.40, 0.60);
        let travel = ease(t, 0.60, 0.82);
        let land = ease(t, 0.82, 1.);
        let scale = (1200. / self.size.x).min(800. / self.size.y).min(1.);
        let bit = |x: bool| x as u8 as f32;
        let scene = Scene {
            size: ((self.size.x * scale) as i32, (self.size.y * scale) as i32),
            cover: txt(&album["cover"]),
            cover_version: album["cover_version"].as_u64().unwrap_or_default(),
            pending: self.next_cover.clone(),
            eye: self.eye(),
            direction: arm_direction(self.groove, self.arm),
            keys: self.keys,
            strobe: self.strobe,
            center: [
                -0.53 + 2.1 * slide * (1. - travel),
                (0.54 + 1.96 * raise) * (1. - land) + 0.444 * land,
                -2.625 * (1. - travel),
            ],
            values: [
                ("rotation", self.angle),
                ("pitch", self.pitch),
                ("room_light", bit(self.light)),
                ("power", bit(self.power)),
                ("lamp", self.lamp),
                ("speed_mix", bit(self.rpm == 45.)),
                ("velocity", self.velocity),
                ("clip_closed", self.clip),
                (
                    "elevation",
                    0.12 * self.lift.max(bit(self.manual)).max(self.drop_time / 0.8)
                        + 0.04 * (1. - self.arm),
                ),
                ("pending_record", bit(self.offered.is_some())),
                ("swap_progress", t),
                ("exchange_angle", tilt * FRAC_PI_2),
                ("exchange_radius", 0.98 + 0.52 * tilt),
            ],
        };
        let renderer = self.worker.as_ref().unwrap();
        let _ = renderer.send.try_send(scene);
        match renderer.frames.try_recv() {
            Ok(r) => r.map(Some),
            Err(std::sync::mpsc::TryRecvError::Empty) => Ok(None),
            Err(_) => Err("OpenGL renderer disconnected".into()),
        }
    }

    fn play(&self, i: usize, album: &Value) {
        let _=self.tx.send(json!({"op":"play","arg":null,"selection":[i],"path":album["path"],"rev":album["revision"]}));
    }
    fn release(&mut self, state: &Value, album: &Value) {
        match std::mem::take(&mut self.drag) {
            Drag::Cue(..) => {
                self.manual = false;
                if let Some(i) = self.cue.take() {
                    if self.active {
                        self.play(i, album)
                    }
                }
            }
            Drag::Scratch {
                position,
                resume,
                moved,
                identity,
                ..
            } => {
                self.restore();
                if state["identity"] == identity && state["playback"] != "stopped" {
                    if moved {
                        self.cmd(
                            "seek",
                            json!(position as f64 / num(&state["duration"]).max(0.01)),
                        )
                    }
                    self.cmd("paused", json!(!resume));
                }
            }
            _ => (),
        }
    }
    fn drag_to(&mut self, p: Vec2, tracks: usize, state: &Value) {
        let q = self.plane(p, 0.453) - HUB;
        match &mut self.drag {
            Drag::Orbit(start, yaw, el) => {
                self.yaw = *yaw - (p.x - start.x) * 0.008;
                self.elevation = (*el + (p.y - start.y) * 0.006).clamp(0.18, 1.35);
            }
            Drag::Pitch => {
                self.pitch = ((self.plane(p, 0.32).y - 0.52) / 0.55).clamp(-1., 1.);
                self.restore()
            }
            Drag::Cue(start, i) => {
                let idx = ((*i as f32 - ((p.x - *start) / 36.).round()).max(0.) as usize)
                    .min(tracks.saturating_sub(1));
                self.cue = Some(idx);
                self.offset = self
                    .offset
                    .min(idx)
                    .max((idx + 1).saturating_sub(self.rows()));
            }
            Drag::Scratch {
                angle,
                position,
                at,
                moved,
                ..
            } if q.length() > 0.15 => {
                let now = q.to_angle();
                let delta = (now - *angle).sin().atan2((now - *angle).cos());
                *angle = now;
                *moved = true;
                self.velocity = (delta * 60. / (TAU * at.elapsed().as_secs_f32().max(0.008)))
                    .clamp(-133., 133.);
                *at = Instant::now();
                self.angle = (self.angle + delta).rem_euclid(TAU);
                *position = (*position + delta * 60. / (TAU * RPM))
                    .clamp(0., num(&state["duration"]) as f32);
                self.rate(
                    self.velocity.abs() / RPM,
                    self.velocity < 0.,
                    self.velocity.abs() < 1.,
                );
            }
            _ => (),
        }
    }
    pub fn event(&mut self, kind: &str, x: f32, y: f32, step: f32, state: &Value, album: &Value) {
        let p = vec2(x, y);
        let tracks = album["tracks"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let count = tracks.len();
        let in_menu = self.menu
            && (10. ..=380.).contains(&x)
            && (44. ..=86. + 28. * self.rows().min(count) as f32).contains(&y);
        let pad = p - self.size + vec2(176., 106.);
        match kind {
            "hover" => {
                self.menu = self.cue.is_some() || in_menu || (x < 42. && y < 48.);
                self.pad = pad.x > -10. && pad.y > -10.;
            }
            "leave" => {
                self.pad = false;
                self.menu = self.cue.is_some();
            }
            "pinch" => self.distance = (self.distance / step).clamp(4.2, 22.),
            "wheel" if in_menu => {
                self.offset = self
                    .offset
                    .saturating_add_signed(-step.signum() as isize)
                    .min(count.saturating_sub(self.rows()))
            }
            "wheel" => {
                self.distance =
                    (self.distance * (-step.clamp(-3., 3.) * 0.09).exp()).clamp(4.2, 22.)
            }
            "drag" => self.drag_to(p, count, state),
            "release" => self.release(state, album),
            "click" => {
                if x < 42. && y < 44. {
                    self.menu = true;
                    return;
                }
                if (44. ..76.).contains(&x) && y < 40. {
                    self.light = !self.light;
                    return;
                }
                if x < 42. && y > self.size.y - 42. {
                    self.full = !self.full;
                    return;
                }
                if in_menu {
                    let row = ((y - 76.) / 28.) as usize;
                    if y >= 76. && row < self.rows() && self.offset + row < count {
                        self.play(self.offset + row, album)
                    }
                    return;
                }
                if self.pad {
                    for (i, pt) in PAD.iter().enumerate() {
                        if pad.distance(*pt) < 20. {
                            match i {
                                0 => self.yaw -= 0.15,
                                1 => self.elevation = (self.elevation + 0.1).min(1.35),
                                2 => {
                                    self.yaw = 0.666;
                                    self.elevation = 0.596;
                                    self.distance = 12.9
                                }
                                3 => self.yaw += 0.15,
                                _ => self.elevation = (self.elevation - 0.1).max(0.18),
                            }
                            return;
                        }
                    }
                }
                if self.swap.is_some() {
                    return;
                }
                if self.offered.is_some() && sleeve_hit(self.eye(), ray(self.eye(), p, self.size)) {
                    self.swap = Some(0.);
                    self.cmd("stop", Value::Null);
                    return;
                }
                let cap = self.plane(p, 0.51);
                let radius = cap
                    .distance(self.plane(p + vec2(16., 0.), 0.51))
                    .max(cap.distance(self.plane(p + vec2(0., 16.), 0.51)))
                    .max(0.20);
                if cap.distance(vec2(-2.03, 0.94)) <= radius {
                    self.power = !self.power;
                    if !self.power {
                        self.cmd("stop", Value::Null)
                    }
                    return;
                }
                let orbit = Drag::Orbit(p, self.yaw, self.elevation);
                if !self.power {
                    self.drag = orbit;
                    return;
                }
                let tip = PIVOT + 2.3 * arm_direction(self.groove, self.arm);
                if self
                    .plane(p, if self.manual { 0.82 } else { 0.55 })
                    .distance(tip)
                    < 0.28
                    && count > 0
                {
                    let i = tracks
                        .iter()
                        .position(|t| {
                            Path::new(&txt(&album["path"])).join(txt(&t[0]))
                                == Path::new(&txt(&state["identity"]))
                        })
                        .unwrap_or(0);
                    self.cue = Some(i);
                    self.drag = Drag::Cue(x, i);
                    self.manual = true;
                    self.menu = true;
                    self.offset = i.saturating_sub(self.rows() / 2);
                    if state["playback"] == "playing" {
                        self.cmd("paused", json!(true))
                    }
                    return;
                }
                let q = self.plane(p, 0.453) - HUB;
                if (0.15..1.50).contains(&q.length())
                    && self.arm == 1.
                    && self.lift == 0.
                    && !self.manual
                    && state["playback"] != "stopped"
                {
                    self.drag = Drag::Scratch {
                        angle: q.to_angle(),
                        at: Instant::now(),
                        position: num(&state["position"]) as f32,
                        resume: state["playback"] == "playing",
                        moved: false,
                        identity: txt(&state["identity"]),
                    };
                    return;
                }
                let a = self.plane(p, 0.32);
                let hit =
                    |x: f32, z: f32, dx: f32, dz: f32| (a.x - x).abs() < dx && (a.y - z).abs() < dz;
                if hit(-1.91, 1.43, 0.26, 0.24) {
                    self.keys[0] = 1.;
                    self.cmd("toggle", Value::Null)
                } else if hit(-1.295, 1.61, 0.26, 0.10) {
                    let low = a.x < -1.295;
                    self.keys[if low { 1 } else { 2 }] = 1.;
                    self.rpm = if low { RPM } else { 45. };
                    self.restore()
                } else if hit(1.35755, -0.012552, 0.13, 0.13) && self.arm == 0. {
                    self.clip = 1. - self.clip
                } else if hit(0.54, 1.54, 0.20, 0.16) {
                    self.lit = !self.lit
                } else if hit(1.93, 0.5, 0.22, 0.65) {
                    self.drag = Drag::Pitch;
                    self.drag_to(p, count, state)
                } else if hit(1.93, 1.29, 0.2, 0.12) {
                    self.pitch = 0.;
                    self.restore()
                } else if hit(1.70, -0.677596, 0.2, 0.18) {
                    self.manual = !self.manual;
                    if self.manual && state["playback"] == "playing" {
                        self.resume_lift = true;
                        self.cmd("paused", json!(true))
                    } else if !self.manual && self.resume_lift {
                        self.resume_lift = false;
                        self.lift = 1.;
                        self.waiting = true;
                    }
                } else {
                    self.drag = orbit
                }
            }
            _ => (),
        }
    }
}
pub const PAD: [Vec2; 5] = [
    vec2(25., 48.),
    vec2(75., 22.),
    vec2(75., 48.),
    vec2(125., 48.),
    vec2(75., 76.),
];
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn geometry() {
        for i in 0..=100 {
            let t = i as f32 / 100.;
            let tip = PIVOT + 2.3 * arm_direction(t, 1.);
            assert!((tip.distance(HUB) - (1.46 - 0.86 * t)).abs() < 0.0001);
        }
    }
    #[test]
    fn strobe_locks_and_reverses() {
        for nominal in [RPM, 45.] {
            for (row, ratio) in [1.064, 1.033, 1., 0.967].into_iter().enumerate() {
                let speed = nominal * ratio;
                let rates = strobe_rates(speed, nominal);
                assert_eq!(rates[row], 0.);
                assert_eq!(rates.iter().filter(|v| **v == 0.).count(), 1);
                assert!(strobe_rates(speed - 0.02, nominal)[row] < 0.);
                assert!(strobe_rates(speed + 0.02, nominal)[row] > 0.);
            }
        }
    }
    #[test]
    #[ignore = "requires a local OpenGL context"]
    fn render_reference_views() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut deck = Deck::new(tx);
        let state = json!({"playback":"playing","identity":"x","position":0,"duration":60});
        let album = json!({"tracks":[["x","X",60]]});
        deck.toggle(&state);
        deck.velocity = RPM;
        for (label, yaw, elevation, distance) in [
            ("left", -0.64, 0.58, 10.6),
            ("top", 0., 1.35, 10.4),
            ("front", 0.32, 0.39, 10.2),
        ] {
            deck.yaw = yaw;
            deck.elevation = elevation;
            deck.distance = distance;
            let frame = deck
                .tick(&album, &state, 1200., 800.)
                .unwrap()
                .unwrap_or_else(|| {
                    deck.worker
                        .as_ref()
                        .unwrap()
                        .frames
                        .recv_timeout(std::time::Duration::from_secs(30))
                        .unwrap()
                        .unwrap()
                });
            let mut rgba = frame.as_bytes(0).unwrap().to_vec();
            for p in rgba.chunks_exact_mut(4) {
                p.swap(0, 2);
            }
            image::save_buffer(
                format!("target/deck-{label}.png"),
                &rgba,
                1200,
                800,
                image::ColorType::Rgba8,
            )
            .unwrap();
        }
    }
    #[test]
    fn gesture() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut d = Deck::new(tx);
        let s = json!({"playback":"playing","identity":"x","position":12,"duration":60});
        let a = json!({"tracks":[["x","X",60]]});
        d.event("click", 58., 20., 0., &s, &a);
        assert!(!d.light);
        d.event("hover", 22., 20., 0., &s, &a);
        assert!(d.menu);
        let distance = d.distance;
        d.event("pinch", 58., 90., crate::pinch_ratio(0.1), &s, &a);
        assert!(d.distance < distance);
        d.event("pinch", 58., 90., crate::pinch_ratio(1. / 1.1 - 1.), &s, &a);
        assert!((distance - d.distance).abs() < 0.001);
        d.event("click", 58., 90., 0., &s, &a);
        assert_eq!(rx.recv().unwrap()["selection"], json!([0]));
        d.event("click", 22., 356., 0., &s, &a);
        assert!(d.full);
    }
}
