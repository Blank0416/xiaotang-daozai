//! 演示录制器：不开窗口，脚本驱动鼠标/键盘/拖放，egui 输出用软件光栅化，
//! 逐帧把 RGBA 写到 stdout（或直接拉起 ffmpeg）。
//!
//! 用法：`cargo run --release --features record --bin daozai-record -- out.mp4`
//! 需要 PATH 里有 ffmpeg。画面里的歌曲、文件、待办都是演示用的假数据。

mod raster;

use eframe::egui::{self, Color32, Event, Pos2, Rect, Shape, Stroke, Vec2};
use daozai::app::{App, Cmd, Env, FrameOut, Options, WIN_H, WIN_W};
use daozai::lyrics;
use daozai::smtc::{NowPlaying, Transport};
use chrono::{Datelike, NaiveDate};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const CW: f32 = 800.0; // 画布（逻辑像素）
const CH: f32 = 250.0;
const PPP: f32 = 2.0;
const FPS: f64 = 60.0;
const WX: f32 = (CW - WIN_W) / 2.0; // 窗口在画布中的位置

/// 面板坐标（相对展开面板左上角）→ 画布坐标
fn p(x: f32, y: f32) -> Pos2 {
    Pos2::new(CW / 2.0 - daozai::app::PW / 2.0 + x, y)
}

#[derive(Clone)]
enum Act {
    /// 在 dur 秒内把鼠标移到目标（缓动）
    Move(Pos2, f64),
    Wait(f64),
    Click,
    Type(&'static str),
    Enter,
    /// 开始/结束拖文件
    DragStart(PathBuf),
    DragDrop,
}

struct Media {
    np: NowPlaying,
    anchor_t: f64,
    anchor_pos: f64,
    polled_at: f64,
}

impl Media {
    fn truth(&self, t: f64) -> f64 {
        if self.np.playing { (self.anchor_pos + t - self.anchor_t).min(self.np.duration) } else { self.anchor_pos }
    }
    fn tick(&mut self, t: f64) {
        // 模拟 SMTC 轮询：每秒刷新一次位置，中间由应用自己外推
        if t - self.polled_at >= 1.0 {
            self.polled_at = t;
            self.np.position = self.truth(t);
        }
    }
    fn apply(&mut self, cmd: Transport, t: f64) {
        let pos = self.truth(t);
        match cmd {
            Transport::Toggle => self.np.playing = !self.np.playing,
            Transport::Seek(s) => {
                self.anchor_pos = s;
                self.anchor_t = t;
                self.np.position = s;
                return;
            }
            _ => {}
        }
        self.anchor_pos = pos;
        self.anchor_t = t;
        self.np.position = pos;
    }
}

fn ease(x: f64) -> f64 {
    // 鼠标轨迹：带一点加减速，像人手
    let x = x.clamp(0.0, 1.0);
    if x < 0.5 { 4.0 * x * x * x } else { 1.0 - (-2.0 * x + 2.0).powi(3) / 2.0 }
}

fn setup_data() -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!("daozai-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let data = root.join("data");
    let files = root.join("files");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(files.join("素材")).unwrap();
    let mk = |name: &str, len: u64| {
        let f = std::fs::File::create(files.join(name)).unwrap();
        f.set_len(len).unwrap();
        files.join(name)
    };
    let shelf = [
        mk("产品方案.pdf", 2_431_000),
        mk("设计稿 v3.png", 1_284_000),
        mk("周报.docx", 48_200),
        files.join("素材"),
    ];
    let drag = mk("会议纪要.md", 6_300);
    let body: String = shelf.iter().map(|p| format!("{}\n", p.display())).collect();
    std::fs::write(data.join("shelf.txt"), body).unwrap();
    std::fs::write(data.join("settings.txt"), "pet=1\nminimal=0\n").unwrap();
    std::fs::write(data.join("todo.txt"), "o|-|回复设计评审意见\nx|2026-10-28|整理上周数据\n").unwrap();
    std::fs::write(data.join("water.txt"), "bottle=2000\ngoal=2000\nstart=2026-10-28\n").unwrap();
    let mut hours = [0u32; 24];
    hours[9] = 250;
    hours[11] = 300;
    hours[13] = 200;
    let hs: Vec<String> = hours.iter().map(|h| h.to_string()).collect();
    std::fs::write(data.join("water-extra.txt"), format!("drunk=750\nrefills=0\nremind=1\nhours={}\n", hs.join(","))).unwrap();
    std::env::set_var("DAOZAI_DATA_DIR", &data);
    (root, drag)
}

fn script(drag: PathBuf) -> Vec<Act> {
    use Act::*;
    let rest = Pos2::new(560.0, 215.0);
    vec![
        Move(rest, 0.0),
        Wait(1.2),
        // 1 悬停展开 → 音乐页
        Move(Pos2::new(424.0, 25.0), 0.55),
        Wait(1.3),
        Move(p(210.5, 118.0), 0.45),
        Wait(0.25),
        Click, // 播放
        Wait(1.6),
        Move(p(240.0, 92.0), 0.4),
        Wait(0.2),
        Click, // 拖进度
        Wait(1.2),
        // 2 右箭头 → 专注
        Move(p(398.0, 68.0), 0.45),
        Wait(0.2),
        Click,
        Wait(0.9),
        Move(p(267.0, 106.5), 0.4),
        Wait(0.2),
        Click, // 开始专注
        Wait(1.8),
        // 3 → 饮水
        Move(p(398.0, 68.0), 0.4),
        Wait(0.15),
        Click,
        Wait(0.9),
        Move(p(74.0, 110.5), 0.45),
        Wait(0.2),
        Click,
        Wait(0.8),
        Click,
        Wait(1.0),
        Move(p(300.0, 80.0), 0.45),
        Wait(0.2),
        Click, // 圆环 ↔ 柱状图
        Wait(1.8),
        // 4 → 置物架
        Move(p(398.0, 68.0), 0.45),
        Wait(0.15),
        Click,
        Wait(0.8),
        Move(p(110.0, 70.0), 0.5),
        Wait(0.5),
        Move(p(250.0, 72.0), 0.6),
        Wait(0.6),
        // 5 → 待办
        Move(p(398.0, 68.0), 0.45),
        Wait(0.15),
        Click,
        Wait(0.9),
        Move(p(78.0, 109.0), 0.45),
        Wait(0.2),
        Click, // 加一个
        Wait(0.5),
        Type("写"),
        Wait(0.12),
        Type("周"),
        Wait(0.12),
        Type("报"),
        Wait(0.5),
        Enter,
        Wait(0.9),
        Move(p(212.0, 46.0), 0.45),
        Wait(0.2),
        Click, // 勾掉
        Wait(1.4),
        // 6 页码豆回到音乐
        Move(p(186.0, 132.8), 0.5),
        Wait(0.2),
        Click,
        Wait(1.4),
        // 7 离开 → 收起
        Move(rest, 0.6),
        Wait(1.3),
        // 8 从桌面拖文件进来
        Move(Pos2::new(640.0, 200.0), 0.3),
        DragStart(drag),
        Wait(0.3),
        Move(Pos2::new(430.0, 22.0), 0.8),
        Wait(0.5),
        Move(p(260.0, 80.0), 0.5),
        Wait(0.4),
        Move(p(180.0, 70.0), 0.5),
        Wait(0.4),
        DragDrop,
        Wait(1.6),
        Move(rest, 0.6),
        // 9 闲置 → 小精灵
        Wait(8.0),
        Move(Pos2::new(420.0, 24.0), 0.6),
        Wait(1.0),
        Move(rest, 0.6),
        Wait(1.4),
    ]
}

/// 预计算一张 Win11 风格的“光晕”壁纸（线性→gamma 后直接存预乘值）。
fn wallpaper(w: usize, h: usize) -> Vec<[f32; 4]> {
    let mut v = vec![[0.0; 4]; w * h];
    for y in 0..h {
        for x in 0..w {
            let u = x as f32 / w as f32;
            let t = y as f32 / h as f32;
            let base = [0.035 + 0.05 * t, 0.075 + 0.07 * t, 0.17 + 0.12 * t];
            let mut c = base;
            let blob = |cx: f32, cy: f32, rx: f32, ry: f32| {
                let dx = (u - cx) / rx;
                let dy = (t - cy) / ry;
                (-(dx * dx + dy * dy)).exp()
            };
            let a = blob(0.5, 1.25, 0.32, 0.75);
            let b = blob(0.18, 1.1, 0.25, 0.5);
            let d = blob(0.85, 1.05, 0.22, 0.45);
            for i in 0..3 {
                let glow = [0.25, 0.55, 1.0][i] * a * 0.75 + [0.45, 0.35, 0.95][i] * b * 0.35 + [0.1, 0.6, 0.9][i] * d * 0.3;
                c[i] = (c[i] + glow).min(1.0);
            }
            // 轻微颗粒，避免色带
            let n = (daozai::anim::hash01((x * 7919 + y * 104729) as u64) - 0.5) * 0.008;
            v[y * w + x] = [c[0] + n, c[1] + n, c[2] + n, 1.0];
        }
    }
    v
}

fn cursor_shapes(at: Pos2, press: f32, dragging: Option<f32>) -> Vec<Shape> {
    let s = 1.0 - 0.08 * press;
    let pts: Vec<Pos2> = [(0.0, 0.0), (0.0, 16.5), (3.9, 12.8), (6.6, 19.0), (9.0, 18.0), (6.4, 12.0), (11.6, 12.0)]
        .iter()
        .map(|(x, y)| at + Vec2::new(*x, *y) * s)
        .collect();
    let mut out = Vec::new();
    if let Some(a) = dragging {
        // 被拖着的文件：半透明小卡片跟在指针右下
        let r = Rect::from_min_size(at + Vec2::new(10.0, 14.0), Vec2::new(30.0, 36.0));
        out.push(Shape::rect_filled(r.translate(Vec2::new(1.5, 2.5)), 5.0, Color32::from_black_alpha((60.0 * a) as u8)));
        out.push(Shape::rect_filled(r, 5.0, Color32::from_rgba_unmultiplied(245, 246, 250, (235.0 * a) as u8)));
        let band = Rect::from_min_size(r.min + Vec2::new(6.0, 23.0), Vec2::new(18.0, 6.5));
        out.push(Shape::rect_filled(band, 2.0, Color32::from_rgba_unmultiplied(90, 120, 255, (255.0 * a) as u8)));
        for i in 0..3 {
            let l = Rect::from_min_size(r.min + Vec2::new(6.0, 7.0 + i as f32 * 4.5), Vec2::new(if i == 2 { 11.0 } else { 18.0 }, 1.8));
            out.push(Shape::rect_filled(l, 1.0, Color32::from_rgba_unmultiplied(150, 152, 162, (255.0 * a) as u8)));
        }
    }
    // 投影
    let shadow: Vec<Pos2> = pts.iter().map(|q| *q + Vec2::new(0.8, 1.4)).collect();
    let tris = [(0, 1, 2), (0, 2, 5), (0, 5, 6), (2, 3, 4), (2, 4, 5)];
    let mesh = |pts: &[Pos2], col: Color32| {
        let mut m = egui::Mesh::default();
        for q in pts {
            m.colored_vertex(*q, col);
        }
        for (a, b, c) in tris {
            m.add_triangle(a, b, c);
        }
        Shape::mesh(m)
    };
    out.push(mesh(&shadow, Color32::from_black_alpha(70)));
    out.push(mesh(&pts, Color32::WHITE));
    out.push(Shape::closed_line(pts, Stroke::new(1.0_f32, Color32::from_gray(12))));
    out
}

fn main() {
    if std::env::args().any(|a|a=="--gallery"){gallery();return;}
    if std::env::args().any(|a|a=="--alarm-check"){alarm_check();return;}
    if std::env::args().any(|a|a=="--alarm-collapsed"){alarm_collapsed_check(false);return;}
    if std::env::args().any(|a|a=="--alarm-stop"){alarm_collapsed_check(true);return;}
if std::env::args().any(|a|a=="--page"){page_check();return;}
    if std::env::args().any(|a|a=="--mail-card"){mail_card_check();return;}
    if std::env::args().any(|a|a=="--mail-hover"){mail_hover_check();return;}
    if std::env::args().any(|a|a=="--hover-nav"){nav_hover_check();return;}
    if std::env::args().any(|a|a=="--hover-btn"){btn_hover_check();return;}
    let out_path = std::env::args().nth(1).unwrap_or_else(|| "daozai-demo.mp4".into());
    let (root, drag_file) = setup_data();

    // DAOZAI_FAST=1：只跑脚本不出画面，调试点击位置用
    let fast = std::env::var("DAOZAI_FAST").is_ok();
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, Options { fetch_lyrics: false, pet_idle: 4.0 });

    let title = "晚风与海";
    let artist = "示例乐队";
    let dur = 214.0;
    let lrc = "[00:58.00]把今天折成纸船\n[01:03.50]放进晚风里慢慢走\n[01:08.80]海面亮起一盏灯\n[01:13.60]像谁在远处等候\n[01:19.00]我们不必急着靠岸\n[01:24.40]月光会替我回头\n[01:30.00]把心事交给潮汐\n[01:35.50]明天也会温柔\n[01:41.00]晚风吹过 你的名字\n[01:46.50]轻轻落在 海的尽头\n[01:52.00]每一朵浪花 都在说\n[01:57.50]别害怕 慢慢走\n[02:03.00]我们不必急着靠岸\n[02:08.40]月光会替我回头\n[02:14.00]风停在你的窗口\n[02:19.60]灯火一盏一盏亮透\n[02:25.20]我们沿着海岸线\n[02:30.80]把夏天慢慢走旧\n[02:36.40]晚风吹过 你的名字\n[02:42.00]轻轻落在 海的尽头\n[02:47.60]每一朵浪花 都在说\n[02:53.20]别害怕 慢慢走\n[03:00.00]（间奏）\n[03:20.00]把今天折成纸船\n";
    app.set_lyrics(title, artist, dur, lyrics::parse_lrc(lrc));
    let mut media = Media {
        np: NowPlaying { title: title.into(), artist: artist.into(), playing: false, position: 63.0, duration: dur, ..Default::default() },
        anchor_t: 0.0,
        anchor_pos: 63.0,
        polled_at: 0.0,
    };

    let (pw, ph) = ((CW * PPP) as usize, (CH * PPP) as usize);
    let mut ras = raster::Raster::new(pw, ph);
    let wall = wallpaper(pw, ph);
    let mut ff = Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{pw}x{ph}"), "-r", "60", "-i", "-"])
        .args(["-c:v", "libx264", "-preset", "slow", "-crf", "15", "-pix_fmt", "yuv420p", "-movflags", "+faststart", &out_path])
        .stdin(Stdio::piped())
        .spawn()
        .expect("需要 ffmpeg");
    let mut pipe = ff.stdin.take().unwrap();
    let mut rgba = Vec::new();

    // 展开脚本为逐帧事件
    let acts = script(drag_file);
    let win = Rect::from_min_size(Pos2::new(WX, 0.0), Vec2::new(WIN_W, WIN_H));
    let mut cursor = Pos2::new(560.0, 215.0);
    let mut region = Rect::NOTHING;
    let mut t = 0.0f64;
    let mut frame_no = 0u64;
    let mut was_inside = false;
    let mut press_t = -10.0f64;
    let mut ripples: Vec<(Pos2, f64)> = Vec::new();
    let mut dragging: Option<PathBuf> = None;
    let mut drag_a = 0.0f32;
    let mut first = true;

    let mut queue: std::collections::VecDeque<Act> = acts.into();
    let mut cur: Option<(Act, f64, Pos2)> = None; // (动作, 开始时间, 起点)
    let mut pending_release = false;

    loop {
        let mut events = Vec::new();
        let mut hovered = Vec::new();
        let mut dropped = Vec::new();
        // ---- 推进脚本 ----
        let mut done = false;
        loop {
            if cur.is_none() {
                match queue.pop_front() {
                    Some(a) => cur = Some((a, t, cursor)),
                    None => {
                        done = true;
                        break;
                    }
                }
            }
            let (a, t0, from) = cur.clone().unwrap();
            match a {
                Act::Move(to, d) => {
                    let k = if d <= 0.0 { 1.0 } else { ease((t - t0) / d) };
                    cursor = from + (to - from) * k as f32;
                    // 轻微弧线
                    let arc = (k * std::f64::consts::PI).sin() as f32 * (to - from).length() * 0.04;
                    cursor.y -= arc;
                    if k >= 1.0 {
                        cursor = to;
                        cur = None;
                        continue;
                    }
                }
                Act::Wait(d) => {
                    if t - t0 >= d {
                        cur = None;
                        continue;
                    }
                }
                Act::Click => {
                    events.push(Event::PointerButton { pos: cursor, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
                    press_t = t;
                    ripples.push((cursor, t));
                    pending_release = true;
                    cur = None;
                }
                Act::Type(s) => {
                    events.push(Event::Text(s.to_string()));
                    cur = None;
                    continue;
                }
                Act::Enter => {
                    events.push(Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() });
                    cur = None;
                    continue;
                }
                Act::DragStart(f) => {
                    dragging = Some(f);
                    cur = None;
                    continue;
                }
                Act::DragDrop => {
                    if let Some(f) = dragging.take() {
                        dropped.push(egui::DroppedFile { path: Some(f), ..Default::default() });
                    }
                    cur = None;
                    continue;
                }
            }
            break;
        }
        if done {
            break;
        }
        if pending_release && t - press_t > 0.09 {
            events.push(Event::PointerButton { pos: cursor, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
            pending_release = false;
        }
        drag_a = daozai::anim::approach(drag_a, if dragging.is_some() { 1.0 } else { 0.0 }, 14.0, 1.0 / 60.0);

        // 鼠标只有在窗口的可交互区域里才会被应用“看见”（与真窗口的区域裁剪一致）
        let inside = region.contains(cursor) && !first;
        if inside {
            events.insert(0, Event::PointerMoved(cursor));
        } else if was_inside {
            events.insert(0, Event::PointerGone);
        }
        if !inside {
            events.retain(|e| !matches!(e, Event::PointerButton { .. }));
        }
        was_inside = inside;
        if let Some(f) = &dragging {
            if inside {
                hovered.push(egui::HoveredFile { path: Some(f.clone()), ..Default::default() });
            }
        }
        if !inside {
            dropped.clear();
        }

        media.tick(t);
        let total = 14 * 3600 + 20 * 60 + t as u64;
        let env = Env {
            t,
            interaction_interval: std::time::Duration::from_secs_f64(1.0 / FPS),
            clock: format!("{:02}:{:02}", total / 3600, total / 60 % 60),
            today: "2026-10-28".into(),
            date: "10月28日 周三".into(),
            battery: Some(76),
            charging: true,
            network: None,
            cursor: Some(cursor),
            desktop_cursor:None,
            cancel_position_drag:false,
            primary_down:None,
            idle_seconds:None,
            screen_locked:false,
            recording:true,
            fullscreen_hidden:false,
            browser_at_top:None,
            media: media.np.clone(),
            volume: Some((62, false)),
            bt: Vec::new(),
            bt_ready: true,
            receivers: Vec::new(),
            screen: None,
            backdrop: None,
            glass_blur: false,
            opaque_surface: false,
            #[cfg(all(windows, feature = "sdk-material"))]
            material_active: false,
            #[cfg(all(windows, feature = "sdk-material"))]
            material_appearance: Default::default(),
        };

        let mut vp = egui::ViewportInfo::default();
        vp.native_pixels_per_point = Some(PPP);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(CW, CH))),
            time: Some(t),
            predicted_dt: 1.0 / 60.0,
            events,
            hovered_files: hovered,
            dropped_files: dropped,
            focused: true,
            viewports: std::iter::once((egui::ViewportId::ROOT, vp)).collect(),
            ..Default::default()
        };
        let dbg_click = raw.events.iter().any(|e| matches!(e, Event::PointerButton { .. }));
        let mut fo: Option<FrameOut> = None;
        let output = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
                fo = Some(app.frame(ui, win, &env));
            });
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Debug, egui::Id::new("demo-cursor")));
            ripples.retain(|(_, t0)| t - t0 < 0.45);
            for (at, t0) in &ripples {
                let k = ((t - t0) / 0.45) as f32;
                let r = 5.0 + 13.0 * daozai::anim::ease_out_cubic(k);
                painter.circle_stroke(*at, r, Stroke::new(1.6_f32, Color32::from_white_alpha((150.0 * (1.0 - k)) as u8)));
            }
            let press = (1.0 - ((t - press_t) / 0.18) as f32).clamp(0.0, 1.0);
            painter.extend(cursor_shapes(cursor, press, if drag_a > 0.01 { Some(drag_a) } else { None }));
        });
        let fo = fo.unwrap();
        if std::env::var("DAOZAI_DEBUG").is_ok() && frame_no % 60 == 0 {
            eprintln!("  t={t:.1} idle={:.1} p={:.2} cur={cursor:?}", app.idle_for(), app.progress());
        }
        if dbg_click && std::env::var("DAOZAI_DEBUG").is_ok() {
            eprintln!("t={t:.2} cur={cursor:?} page={} region={:?} hit={:?}", app.page(), fo.region, fo.hit);
        }
        region = fo.region.translate(Vec2::new(WX, 0.0)); // FrameOut 是窗口局部坐标
        for c in fo.cmds {
            if let Cmd::Media(m) = c {
                media.apply(m, t);
            }
        }
        first = false;

        if fast {
            frame_no += 1;
            t = frame_no as f64 / FPS;
            continue;
        }
        ras.update_textures(&output.textures_delta);
        let prims = ctx.tessellate(output.shapes, output.pixels_per_point);
        ras.buf.copy_from_slice(&wall);
        ras.draw(&prims, output.pixels_per_point);
        ras.free_textures(&output.textures_delta);
        ras.to_rgba8(&mut rgba);
        if pipe.write_all(&rgba).is_err() {
            break;
        }
        if let Ok(dir) = std::env::var("DAOZAI_DUMP") {
            if let Ok(every) = std::env::var("DAOZAI_DUMP_EVERY") {
                let n: u64 = every.parse().unwrap_or(30);
                if frame_no % n == 0 {
                    let _ = std::fs::write(format!("{dir}/f_{frame_no:05}.rgba"), &rgba);
                }
            }
        }
        frame_no += 1;
        t = frame_no as f64 / FPS;
    }
    drop(pipe);
    let _ = ff.wait();
    let _ = std::fs::remove_dir_all(root);
    eprintln!("{frame_no} 帧 → {out_path}");
}

/// 收起态响铃自检：岛先收着在胶囊里待着，等闹钟到点，再逐帧导出，
/// 核对面板有没有被撑到正确尺寸（用户现场：收起态响铃只露出左上角一截）。
fn alarm_collapsed_check(stop: bool) {
    let (root, _) = setup_data();
    let data = root.join("data");
    let dest = std::env::args().nth(2).unwrap_or_else(|| "alarm-collapsed".into());
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::write(data.join("alarms.txt"), "a|1|10:28|127||5||||该起来了\n").unwrap();
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, Options { fetch_lyrics: false, pet_idle: 45.0 });
    let mut ras = raster::Raster::new(1280, 380);
    // stop 场景：响铃稳定后在第 380 帧直接调用 dismiss_alarm，模拟用户点「停止」，再看面板还正不正。
    let shots: &[usize] = if stop { &[370, 379, 381, 383, 386, 390, 399, 430, 470, 500] } else { &[330, 345, 350, 351, 352, 354, 356, 360, 370, 399] };
    let total = if stop { 501 } else { 400 };
    let tag = if stop { "stopped" } else { "collapsed" };
    for frame in 0..total {
        let t = frame as f64 / 60.0;
        let clock = if frame >= 350 { "10:28:00" } else { "10:27:00" };
        let env = Env { t, clock: clock.into(), today: "2026-10-28".into(), date: "10月28日 周三".into(), battery: Some(76), charging: true, cursor: None, idle_seconds: Some(0.0), ..Default::default() };
        // 只在首帧切页：show_page 会顺带强制展开 4 秒，每帧调用就永远复现不出收起态。
        if frame == 0 { app.show_page(9); }
        if stop && frame == 380 { app.dismiss_alarm(); }
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 190.0))), time: Some(t), viewports: std::iter::once((egui::ViewportId::ROOT, egui::ViewportInfo { native_pixels_per_point: Some(2.0), ..Default::default() })).collect(), ..Default::default() };
        let output = ctx.run(raw, |ctx| { egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::from_rgb(23, 28, 45))).show(ctx, |ui| { let win = ui.max_rect(); app.frame(ui, win, &env); }); });
        ras.update_textures(&output.textures_delta);
        if shots.contains(&frame) {
            let mut rgba = vec![];
            ras.buf.fill([0.09, 0.11, 0.18, 1.0]);
            ras.draw(&ctx.tessellate(output.shapes, output.pixels_per_point), output.pixels_per_point);
            ras.to_rgba8(&mut rgba);
            std::fs::write(format!("{dest}/{tag}-{frame:03}.rgba"), &rgba).unwrap();
            eprintln!("frame {frame} progress={:.3} page={}", app.progress(), app.page());
        }
        ras.free_textures(&output.textures_delta);
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// 闹钟页自检：空状态、三条闹钟、编辑弹层、响铃四帧，导出原始 RGBA 供人工核对版式。
fn alarm_check() {
    let (root, _) = setup_data();
    let data = root.join("data");
    let dest = std::env::args().nth(2).unwrap_or_else(|| "alarm-preview".into());
    std::fs::create_dir_all(&dest).unwrap();
    let three = "a|1|07:30|127||5||||起床\na|1|09:00|31||5||||周会提醒\na|0|22:15|0|2026-11-15|5||||睡前一刻\n";
    let due = "a|1|10:28|127||5||||该起来了\n";
    for (scene, body) in [(0usize, ""), (1usize, three), (2usize, three), (3usize, due), (4usize, three)] {
        std::fs::write(data.join("alarms.txt"), body).unwrap();
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Options { fetch_lyrics: false, pet_idle: 45.0 });
        let mut ras = raster::Raster::new(1280, 380);
        let mut rgba = vec![];
        for frame in 0..40 {
            let t = frame as f64 / 60.0;
            let env = Env { t, clock: "10:28:00".into(), today: "2026-10-28".into(), date: "10月28日 周三".into(), battery: Some(76), charging: true, cursor: None, idle_seconds: Some(0.0), ..Default::default() };
            app.show_page(9);
            if scene == 2 { app.demo_alarm_editor(&env); }
            if scene == 3 { app.demo_alarm_ring(); }
            if scene == 4 { app.demo_alarm_countdown(); }
            if frame == 39 {
                eprintln!("scene {scene} page={} alarms={:?}", app.page(), std::fs::read_to_string(daozai::model::config_dir().join("alarms.txt")).map(|t| t.len()));
            }
            let events: Vec<Event> = vec![];
            let raw = egui::RawInput { events, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 190.0))), time: Some(t), viewports: std::iter::once((egui::ViewportId::ROOT, egui::ViewportInfo { native_pixels_per_point: Some(2.0), ..Default::default() })).collect(), ..Default::default() };
            let output = ctx.run(raw, |ctx| { egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::from_rgb(23, 28, 45))).show(ctx, |ui| { let win = ui.max_rect(); app.frame(ui, win, &env); }); });
            ras.update_textures(&output.textures_delta);
            if frame == 39 {
                ras.buf.fill([0.09, 0.11, 0.18, 1.0]);
                ras.draw(&ctx.tessellate(output.shapes, output.pixels_per_point), output.pixels_per_point);
                ras.to_rgba8(&mut rgba);
            }
            ras.free_textures(&output.textures_delta);
        }
        std::fs::write(format!("{dest}/alarm-{scene}.rgba"), &rgba).unwrap();
        eprintln!("scene {scene} 已导出");
    }
    let _ = std::fs::remove_dir_all(root);
}

/// 邮件验证码大卡自检：`daozai-record --mail-card <输出目录>`。
/// 依次导出常态 / 悬停 / 点过之后的帧，用来检查复制胶囊的范围、悬停描边与「已复制」反馈。
fn mail_card_check() {
    let (root, _) = setup_data();
    let dest = std::env::args().nth(2).unwrap_or_else(|| "mail-card".into());
    std::fs::create_dir_all(&dest).unwrap();
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, Options { fetch_lyrics: false, pet_idle: 45.0 });
    app.record_demo_mail_code("GitHub", "[GitHub] Please verify your device", "482913");
    app.show_page(5);
    // 复制胶囊中心（面板局部坐标 → 窗口逻辑坐标）
    let btn = Pos2::new((640.0 - daozai::app::PW) / 2.0 + 62.0, 107.0);
    let mut ras = raster::Raster::new(1280, 380);
    for frame in 0..96 {
        let t = frame as f64 / 60.0;
        let mut events: Vec<egui::Event> = Vec::new();
        if frame == 30 {
            events.push(egui::Event::PointerMoved(btn));
        }
        if frame == 60 {
            events.push(egui::Event::PointerButton { pos: btn, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
        }
        if frame == 61 {
            events.push(egui::Event::PointerButton { pos: btn, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
        }
        let env = Env { t, clock: "10:28:00".into(), today: "2026-10-28".into(), date: "10月28日 周三".into(), battery: Some(76), charging: true, cursor: None, idle_seconds: Some(0.0), ..Default::default() };
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 190.0))), time: Some(t), events, viewports: std::iter::once((egui::ViewportId::ROOT, egui::ViewportInfo { native_pixels_per_point: Some(2.0), ..Default::default() })).collect(), ..Default::default() };
        let output = ctx.run(raw, |ctx| { egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::from_rgb(23, 28, 45))).show(ctx, |ui| { let win = ui.max_rect(); app.frame(ui, win, &env); }); });
        ras.update_textures(&output.textures_delta);
        let name = match frame { 24 => Some("mail-idle"), 58 => Some("mail-hover"), 66 => Some("mail-copied"), _ => None };
        if let Some(name) = name {
            let mut rgba = vec![];
            ras.buf.fill([0.09, 0.11, 0.18, 1.0]);
            ras.draw(&ctx.tessellate(output.shapes, output.pixels_per_point), output.pixels_per_point);
            ras.to_rgba8(&mut rgba);
            std::fs::write(format!("{dest}/{name}.rgba"), &rgba).unwrap();
            eprintln!("{name} 已导出 → {dest}/{name}.rgba");
        }
        ras.free_textures(&output.textures_delta);
    }
    let _ = std::fs::remove_dir_all(root);
}

/// 邮件页可点元素悬停自检：`daozai-record --mail-hover <输出目录>`。
/// 指针依次停在「全部已读 / 未读标签 / 状态行 / 回收站 / 行内标为已读 / 行内删除」上，各导一帧，
/// 用来人工确认虚线框和光晕是不是正好套在可点范围上、有没有出界。
fn mail_hover_check() {
    let (root, _) = setup_data();
    let dest = std::env::args().nth(2).unwrap_or_else(|| "mail-hover".into());
    std::fs::create_dir_all(&dest).unwrap();
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, Options { fetch_lyrics: false, pet_idle: 45.0 });
    app.record_demo_mail_code("GitHub", "[GitHub] Please verify your device", "482913");
    app.record_demo_mail_ready();
    app.show_page(5);
    // 面板局部坐标：列表左边界 182、首行上沿 54、行高 34；行内元素以行 Card 原点为基准再偏移。
    let targets: [(&str, f32, f32); 6] = [
        ("read-all", 351.5, 42.5),
        ("tab-unread", 264.0, 42.5),
        ("status", 105.0, 131.0),
        ("trash-open", 370.0, 130.0),
        ("row-seen", 182.0 + 151.0, 54.0 + 8.0),
        ("row-delete", 182.0 + 172.0, 54.0 + 8.0),
    ];
    let mut ras = raster::Raster::new(1280, 380);
    let mut frame_no = 0usize;
    for (name, x, y) in targets {
        // 画布是 640×190（不是录制演示用的 CW=800），所以这里不能用 p()。
        let target = Pos2::new((640.0 - daozai::app::PW) / 2.0 + x, y);
        for i in 0..40 {
            let t = frame_no as f64 / 60.0;
            let mut events: Vec<egui::Event> = Vec::new();
            if i == 10 {
                events.push(egui::Event::PointerMoved(target));
            }
            let env = Env { t, clock: "10:28:00".into(), today: "2026-10-28".into(), date: "10月28日 周三".into(), battery: Some(76), charging: true, cursor: None, idle_seconds: Some(0.0), ..Default::default() };
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 190.0))), time: Some(t), events, viewports: std::iter::once((egui::ViewportId::ROOT, egui::ViewportInfo { native_pixels_per_point: Some(2.0), ..Default::default() })).collect(), ..Default::default() };
            let output = ctx.run(raw, |ctx| { egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::from_rgb(23, 28, 45))).show(ctx, |ui| { let win = ui.max_rect(); app.frame(ui, win, &env); }); });
            ras.update_textures(&output.textures_delta);
            if i == 36 {
                let mut rgba = vec![];
                ras.buf.fill([0.09, 0.11, 0.18, 1.0]);
                ras.draw(&ctx.tessellate(output.shapes, output.pixels_per_point), output.pixels_per_point);
                ras.to_rgba8(&mut rgba);
                std::fs::write(format!("{dest}/hover-{name}.rgba"), &rgba).unwrap();
                eprintln!("hover-{name} 已导出 → {dest}/hover-{name}.rgba");
            }
            ras.free_textures(&output.textures_delta);
            frame_no += 1;
        }
    }
    let _ = std::fs::remove_dir_all(root);
}

/// 通用按钮悬停自检：`daozai-record --hover-nav <输出目录>`。
/// 依次检查左右翻页箭头（每页都有）与日程页的「上一月 / 下一月」箭头。
fn nav_hover_check() {
    let (root, _) = setup_data();
    let dest = std::env::args().nth(2).unwrap_or_else(|| "hover-nav".into());
    std::fs::create_dir_all(&dest).unwrap();
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, Options { fetch_lyrics: false, pet_idle: 45.0 });
    app.show_page(5);
    let mut ras = raster::Raster::new(1280, 380);
    let mut frame_no = 0usize;
    let shots: [(usize, &str, f32, f32); 4] = [
        (5, "nav-left", 21.0, 68.0),
        (5, "nav-right", 398.0, 68.0),
        (7, "cal-prev", 45.0, 80.0),
        (7, "cal-next", 129.0, 80.0),
    ];
    let mut current = 5usize;
    for (page, name, x, y) in shots {
        if page != current {
            app.show_page(page);
            current = page;
            // 切页动画走完再截图，否则拍到的还是过渡中的样子
            for _ in 0..40 {
                let t = frame_no as f64 / 60.0;
                let env = Env { t, clock: "10:28:00".into(), today: "2026-10-28".into(), date: "10月28日 周三".into(), battery: Some(76), charging: true, cursor: None, idle_seconds: Some(0.0), ..Default::default() };
                let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 190.0))), time: Some(t), viewports: std::iter::once((egui::ViewportId::ROOT, egui::ViewportInfo { native_pixels_per_point: Some(2.0), ..Default::default() })).collect(), ..Default::default() };
                let output = ctx.run(raw, |ctx| { egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::from_rgb(23, 28, 45))).show(ctx, |ui| { let win = ui.max_rect(); app.frame(ui, win, &env); }); });
                ras.update_textures(&output.textures_delta);
                ras.free_textures(&output.textures_delta);
                frame_no += 1;
            }
        }
        let target = Pos2::new((640.0 - daozai::app::PW) / 2.0 + x, y);
        for i in 0..40 {
            let t = frame_no as f64 / 60.0;
            let mut events: Vec<egui::Event> = Vec::new();
            if i == 10 {
                events.push(egui::Event::PointerMoved(target));
            }
            let env = Env { t, clock: "10:28:00".into(), today: "2026-10-28".into(), date: "10月28日 周三".into(), battery: Some(76), charging: true, cursor: None, idle_seconds: Some(0.0), ..Default::default() };
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 190.0))), time: Some(t), events, viewports: std::iter::once((egui::ViewportId::ROOT, egui::ViewportInfo { native_pixels_per_point: Some(2.0), ..Default::default() })).collect(), ..Default::default() };
            let output = ctx.run(raw, |ctx| { egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::from_rgb(23, 28, 45))).show(ctx, |ui| { let win = ui.max_rect(); app.frame(ui, win, &env); }); });
            ras.update_textures(&output.textures_delta);
            if i == 36 {
                let mut rgba = vec![];
                ras.buf.fill([0.09, 0.11, 0.18, 1.0]);
                ras.draw(&ctx.tessellate(output.shapes, output.pixels_per_point), output.pixels_per_point);
                ras.to_rgba8(&mut rgba);
                std::fs::write(format!("{dest}/hover-{name}.rgba"), &rgba).unwrap();
                eprintln!("hover-{name} 已导出 → {dest}/hover-{name}.rgba");
            }
            ras.free_textures(&output.textures_delta);
            frame_no += 1;
        }
    }
    let _ = std::fs::remove_dir_all(root);
}

/// 单页自检：把演示数据下的某一页导出成原始 RGBA，便于和别的页面逐像素对照。
/// 用法：`daozai-record --page <页面号> <输出目录> [--empty]`（`--empty` 清空待办与闹钟，看空状态）。
fn page_check() {
    let (root, _) = setup_data();
    let data = root.join("data");
    let page: usize = std::env::args().nth(2).and_then(|a| a.parse().ok()).unwrap_or(4);
    let dest = std::env::args().nth(3).unwrap_or_else(|| "page-preview".into());
    std::fs::create_dir_all(&dest).unwrap();
    if std::env::args().any(|a| a == "--plugins") {
        // 复现线上底栏：把本机真实安装的本地插件记录拷进临时数据目录，
        // 快捷切换图标带的配色只有装了 navigation.shortcuts 插件才会出现。
        if let Some(roaming) = std::env::var_os("APPDATA") {
            let src = std::path::PathBuf::from(roaming).join("Daozai").join("local-plugins");
            let dst = data.join("local-plugins");
            std::fs::create_dir_all(&dst).unwrap();
            if let Ok(entries) = std::fs::read_dir(&src) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
                    if name.starts_with("local-") && name.ends_with(".json") {
                        let _ = std::fs::copy(&path, dst.join(&name));
                    }
                }
            }
            // 线上底栏最挤的情况：页面全开 + 插件状态页，一起复现。
            let island = std::env::var("DAOZAI_DEBUG_ISLAND").unwrap_or_else(|_| "100".into());
            std::fs::write(data.join("settings.txt"),
                format!("pet=1\nminimal=0\nshow_page_shortcuts=1\nvisible_pages=111111111111\nisland_size={island}\n")).unwrap();
        }
    }
    if std::env::args().any(|a| a == "--empty") {
        std::fs::write(data.join("todo.txt"), "").unwrap();
        std::fs::write(data.join("alarms.txt"), "").unwrap();
    }
    let mut now_clock = "10:28:00".to_string();
    let mut today = "2026-10-28".to_string();
    let mut date_label = "10月28日 周三".to_string();
    if let Some(index) = std::env::args().position(|a| a == "--today") {
        if let Some(value) = std::env::args().nth(index + 1) {
            if let Ok(date) = NaiveDate::parse_from_str(&value, "%Y-%m-%d") {
                let weekday = ["周一","周二","周三","周四","周五","周六","周日"][date.weekday().num_days_from_monday() as usize];
                date_label = format!("{}月{}日 {weekday}", date.month(), date.day());
                today = value;
            }
        }
    }
    if std::env::args().any(|a| a == "--stale") {
        // 复现用户现场：23:47 时那条「今天 11:30」的一次性闹钟已经过点。
        std::fs::write(data.join("alarms.txt"), "a|1|11:30|0|2026-11-14|5||||洗衣服\na|1|09:00|31||5||||周会提醒\n").unwrap();
        now_clock = "23:47:00".into();
        today = "2026-11-14".into();
        date_label = "11月14日 周六".into();
    }
    // 无线设备自检：注入与真实机器一致的三台 2.4G 设备（耳机/鼠标/键盘），
    // 页面渲染、常驻条与卡片都走线上同一条代码路径。
    let mut demo_bt: Vec<daozai::bt::Device> = Vec::new();
    if std::env::args().any(|a| a == "--wireless-demo") {
        fn dev(id: &str, name: &str, level: u8, kind: daozai::bt::DeviceKind) -> daozai::bt::Device {
            let mut d = daozai::bt::Device::default();
            d.id = id.into();
            d.name = name.into();
            d.battery = Some(level);
            d.kind = kind;
            d.connected = true;
            let now = std::time::Instant::now();
            let charging = match kind {
                daozai::bt::DeviceKind::Keyboard | daozai::bt::DeviceKind::Headphones => Some(true),
                _ => Some(false),
            };
            d.reading = Some(daozai::bt::BatteryReading {
                percent: level,
                source: daozai::bt::BatterySource::UsbReceiver,
                observed: now,
                value_since: now,
                charging,
                approximate: matches!(kind, daozai::bt::DeviceKind::Mouse),
            });
            d
        }
        demo_bt = vec![
            dev("usb:USB\\VID_1532&PID_0A55\\DEMO", "雷蛇 BlackShark V3 Pro Xbox 耳机", 56, daozai::bt::DeviceKind::Headphones),
            dev("usb:USB\\VID_24AE&PID_146E\\DEMO", "雷柏 2.4G 无线鼠标", 100, daozai::bt::DeviceKind::Mouse),
            dev("usb:USB\\VID_0B05&PID_1AD0\\DEMO", "ROG 影魔键盘", 100, daozai::bt::DeviceKind::Keyboard),
        ];
    }
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, Options { fetch_lyrics: false, pet_idle: 45.0 });
    if let Ok(date) = NaiveDate::parse_from_str(&today, "%Y-%m-%d") { app.select_calendar_day(date); }
    let mut ras = raster::Raster::new(1280, 480);
    let mut rgba = vec![];
    for frame in 0..40 {
        let t = frame as f64 / 60.0;
        let env = Env { t, clock: now_clock.clone(), today: today.clone(), date: date_label.clone(), battery: Some(76), charging: true, cursor: None, idle_seconds: Some(0.0), bt: demo_bt.clone(), bt_ready: true, ..Default::default() };
        app.show_page(page);
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 240.0))), time: Some(t), viewports: std::iter::once((egui::ViewportId::ROOT, egui::ViewportInfo { native_pixels_per_point: Some(2.0), ..Default::default() })).collect(), ..Default::default() };
        let output = ctx.run(raw, |ctx| { egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::from_rgb(23, 28, 45))).show(ctx, |ui| { let win = ui.max_rect(); app.frame(ui, win, &env); }); });
        ras.update_textures(&output.textures_delta);
        if frame == 39 {
            ras.buf.fill([0.09, 0.11, 0.18, 1.0]);
            ras.draw(&ctx.tessellate(output.shapes, output.pixels_per_point), output.pixels_per_point);
            ras.to_rgba8(&mut rgba);
        }
        ras.free_textures(&output.textures_delta);
    }
    std::fs::write(format!("{dest}/page-{page}.rgba"), &rgba).unwrap();
    eprintln!("page {page} 已导出 → {dest}/page-{page}.rgba");
    let _ = std::fs::remove_dir_all(root);
}

/// 将实际渲染的六个页面、休息状态与提醒导出，供回归检查。
fn gallery() {
    let (root,_)=setup_data();
    let dest=std::env::args().nth(2).unwrap_or_else(||"preview".into());
    std::fs::create_dir_all(&dest).unwrap();
    for scene in 0..23 {
        let ctx=egui::Context::default();
        let mut app=App::new(&ctx,Options{fetch_lyrics:false,pet_idle:45.0});
        app.settings.pet=true;
        let mut ras=raster::Raster::new(1280,380);
        let mut rgba=vec![];
        for frame in 0..75 {
            let t=frame as f64/60.0;
            if scene<5 {app.show_page(scene);} if (11..14).contains(&scene){app.open_settings_category(scene-10);}
            if scene==9 && frame==0 {app.alert("喝水时间到了","休息一下，喝 250 ml 水吧",2,false);}
            if scene==14 && frame==0 {app.alert("专注计时","该休息了",1,false);}
            if scene==15 && frame==0 {app.alert("系统音量","音量 67%",5,false);}
            if scene==16 {app.settings.minimal=true;}
            if scene==17 && frame==0 {app.receive_notification("聊天应用".into(),"whatsapp.preview".into(),"你好，下午见".into());}
            if scene==18 && frame>0 {app.show_sit_view(42.0);}
            if scene==19 && frame==0 {app.alert(daozai::app::SIT_TITLE,"已连续坐了 60 分钟",2,false);}
            if scene==20 && frame==1 {app.show_sit_view(42.0);app.open_settings_category(1);}
            if scene==21 && frame>0 {app.show_sit_view(65.0);}
            if scene==22 && frame==1 {app.open_settings_category(1);app.show_health_time();}
            let idle=if scene==7{60.0}else if scene==8{200.0}else{0.0};
            let env=Env{t,clock:"10:28:00".into(),today:"2026-10-28".into(),date:"10月28日 周三".into(),battery:Some(76),charging:true,cursor:if scene<6{Some(Pos2::new(320.0,60.0))}else{None},idle_seconds:Some(idle),recording:true,..Default::default()};
            let raw=egui::RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(640.0,190.0))),time:Some(t),viewports:std::iter::once((egui::ViewportId::ROOT,egui::ViewportInfo{native_pixels_per_point:Some(2.0),..Default::default()})).collect(),..Default::default()};
            let output=ctx.run(raw,|ctx|{egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::from_rgb(23,28,45))).show(ctx,|ui|{let win=ui.max_rect();app.frame(ui,win,&env);});});
            ras.update_textures(&output.textures_delta);
            if frame==74 {
                ras.buf.fill([0.09,0.11,0.18,1.0]);
                ras.draw(&ctx.tessellate(output.shapes,output.pixels_per_point),output.pixels_per_point);
                ras.to_rgba8(&mut rgba);
            }
            ras.free_textures(&output.textures_delta);
        }
        let path=format!("{dest}/scene-{scene}.png");
        let mut ff=Command::new("ffmpeg").args(["-y","-loglevel","error","-f","rawvideo","-pix_fmt","rgba","-s","1280x380","-i","-","-frames:v","1",&path]).stdin(Stdio::piped()).spawn().unwrap();
        ff.stdin.take().unwrap().write_all(&rgba).unwrap();assert!(ff.wait().unwrap().success());
    }
    // 仅移除本次创建的独立演示目录。
    let _=std::fs::remove_dir_all(root);
}

/// 通用按钮悬停自检：`daozai-record --hover-btn <输出目录>`。
/// 覆盖专注设置、置物架「添加」、AI 额度「刷新」、天气「刷新」等纯文字按钮。
fn btn_hover_check() {
    let (root, _) = setup_data();
    let dest = std::env::args().nth(2).unwrap_or_else(|| "hover-btn".into());
    std::fs::create_dir_all(&dest).unwrap();
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx, Options { fetch_lyrics: false, pet_idle: 45.0 });
    app.show_page(1);
    let mut ras = raster::Raster::new(1280, 380);
    let mut frame_no = 0usize;
    let shots: [(usize, &str, f32, f32); 5] = [
        (1, "focus-settings", 111.0, 18.0),
        (3, "shelf-add", 330.0, 19.0),
        (6, "quota-refresh", 326.0, 18.0),
        (7, "calendar-connect", 326.0, 103.0),
        (8, "weather-refresh", 326.0, 18.0),
    ];
    let mut current = 1usize;
    for (page, name, x, y) in shots {
        if page != current {
            app.show_page(page);
            current = page;
            for _ in 0..40 {
                let t = frame_no as f64 / 60.0;
                let env = Env { t, clock: "10:28:00".into(), today: "2026-10-28".into(), date: "10月28日 周三".into(), battery: Some(76), charging: true, cursor: None, idle_seconds: Some(0.0), ..Default::default() };
                let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 190.0))), time: Some(t), viewports: std::iter::once((egui::ViewportId::ROOT, egui::ViewportInfo { native_pixels_per_point: Some(2.0), ..Default::default() })).collect(), ..Default::default() };
                let output = ctx.run(raw, |ctx| { egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::from_rgb(23, 28, 45))).show(ctx, |ui| { let win = ui.max_rect(); app.frame(ui, win, &env); }); });
                ras.update_textures(&output.textures_delta);
                ras.free_textures(&output.textures_delta);
                frame_no += 1;
            }
        }
        let target = Pos2::new((640.0 - daozai::app::PW) / 2.0 + x, y);
        for i in 0..40 {
            let t = frame_no as f64 / 60.0;
            let mut events: Vec<egui::Event> = Vec::new();
            if i == 10 {
                events.push(egui::Event::PointerMoved(target));
            }
            let env = Env { t, clock: "10:28:00".into(), today: "2026-10-28".into(), date: "10月28日 周三".into(), battery: Some(76), charging: true, cursor: None, idle_seconds: Some(0.0), ..Default::default() };
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 190.0))), time: Some(t), events, viewports: std::iter::once((egui::ViewportId::ROOT, egui::ViewportInfo { native_pixels_per_point: Some(2.0), ..Default::default() })).collect(), ..Default::default() };
            let output = ctx.run(raw, |ctx| { egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::from_rgb(23, 28, 45))).show(ctx, |ui| { let win = ui.max_rect(); app.frame(ui, win, &env); }); });
            ras.update_textures(&output.textures_delta);
            if i == 36 {
                let mut rgba = vec![];
                ras.buf.fill([0.09, 0.11, 0.18, 1.0]);
                ras.draw(&ctx.tessellate(output.shapes, output.pixels_per_point), output.pixels_per_point);
                ras.to_rgba8(&mut rgba);
                std::fs::write(format!("{dest}/hover-{name}.rgba"), &rgba).unwrap();
                eprintln!("hover-{name} 已导出 → {dest}/hover-{name}.rgba");
            }
            ras.free_textures(&output.textures_delta);
            frame_no += 1;
        }
    }
    let _ = std::fs::remove_dir_all(root);
}
