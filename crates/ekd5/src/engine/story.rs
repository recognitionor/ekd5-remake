//! 이야기 장면 (원작 장면 종류 2 = FUN_0042af27 / FUN_0040c017 / FUN_0042c994 / FUN_0042fa65).
//! 배경: MMAP[번호+40] (8×8 타일 80×50, FUN_00429dc3), 팔레트 PMPALET[번호+40], 화면 y=40 에 640×400.
//! 인물: PMAPOBJ[2s] 앞모습 / [2s+1] 뒷모습 (48×64 × 20프레임), 좌우 반전본 포함 4방향 (FUN_0042933a).
//! 좌표 (원작 FUN_00429995): sx = (x−y)·8 − 8 + 폭·4 − 스크롤x·8, sy = (x+y)·4 − 8z − (스크롤y·8 − 8), 화면 y += 40.

use super::assets::Assets;
use super::screen::{Pic, Screen};
use super::{Input, Packs, Pending};
use crate::font::{self, Font};
use crate::palette::{self, Palette};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct Page {
    pub person: Option<usize>,
    pub face: Option<u16>,
    pub name: String,
    pub lines: Vec<String>,
}

pub struct Actor {
    pub id: usize,
    /// 그림 번호 (PMAPOBJ)
    pub sprite: u16,
    pub x: f32,
    pub y: f32,
    pub dir: i32,
    pub pose: i32,
    pub target: Option<(f32, f32)>,
    /// 다 걸은 뒤 바라볼 방향 (스크립트 지정)
    pub end_dir: i32,
    pub step: u32,
    pub images: Rc<[Pic; 4]>,
}

pub struct Story {
    pub bg: Option<Pic>,
    pub map_w: i32,
    pub scroll: (i32, i32),
    pub actors: Vec<Actor>,
    pub sprites: HashMap<u16, Rc<[Pic; 4]>>,
    pub pages: Vec<Page>,
    pub page: usize,
    pub face: Option<Pic>,
    /// 쪽마다 얼굴 (여러 사람이 이어 말하면 쪽마다 바뀜)
    pub faces: Vec<Option<Pic>>,
    /// 전투: 쪽마다 말하는 부대 (칸, 화면 y) — 말풍선이 그 부대를 가리킴
    pub page_cells: Vec<Option<((i32, i32), i32)>>,
    pub left: bool,
    pub last_speaker: Option<usize>,
    pub choices: Vec<String>,
    pub choice_sel: usize,
    /// 해설 창 (얼굴/이름 없음, 가운데)
    pub narration: bool,
    /// 지도 자막 줄들
    pub caption: Vec<String>,
    pub caption_clear_after: bool,
    /// 지도 표식 (인물, x, y, 얼굴, 이름)
    pub markers: Vec<(usize, i32, i32, Option<Pic>, String)>,
    pub place_name: String,
    pub chapter_name: String,
    pub title_timer: u32,
    pub card: Option<String>,
    /// 누르면 지우는 자막 (op69)
    pub card_key: bool,
    /// 장 제목 카드 (op67, 원작 FUN_0040bd20): 검은 화면 가운데 큰 글자
    pub big_card: Option<super::duel::Mask>,
    /// 전투 중 말하는 부대의 화면 y (창 위치 결정)
    pub speaker_y: Option<i32>,
    /// 전투 중 말하는 부대의 칸 — 창을 그 옆에 붙이고 화살표로 가리킴 (원작 FUN_0042efde)
    pub speaker_cell: Option<(i32, i32)>,
    /// 전투 화면 위치 (전투가 그릴 때 넣어 줌)
    pub cam: (i32, i32),
    /// 말풍선 화살표 16×16 (MARK.E5 0x194C0 세로, 0x193C0 가로)
    pub arrows: Option<Rc<(Vec<u8>, Vec<u8>)>>,
    /// MARK.E5 (이야기 장면 말풍선 표시)
    pub mark: Rc<Vec<u8>>,
}

impl Default for Story {
    fn default() -> Self {
        Self {
            bg: None,
            map_w: 200,
            scroll: (0x3C, 0x19),
            actors: Vec::new(),
            sprites: HashMap::new(),
            pages: Vec::new(),
            page: 0,
            face: None,
            faces: Vec::new(),
            page_cells: Vec::new(),
            left: false,
            last_speaker: None,
            choices: Vec::new(),
            choice_sel: 0,
            narration: false,
            caption: Vec::new(),
            caption_clear_after: false,
            markers: Vec::new(),
            place_name: String::new(),
            chapter_name: String::new(),
            title_timer: 0,
            card: None,
            card_key: false,
            big_card: None,
            speaker_y: None,
            speaker_cell: None,
            cam: (0, 0),
            arrows: None,
            mark: Rc::new(Vec::new()),
        }
    }
}

/// 8×8 타일 80×50 → 640×400
fn untile(d: &[u8]) -> Pic {
    let mut px = vec![0u8; 640 * 400];
    for t in 0..4000 {
        let (tx, ty) = (t % 80, t / 80);
        for y in 0..8 {
            let s = t * 64 + y * 8;
            let o = (ty * 8 + y) * 640 + tx * 8;
            if let Some(src) = d.get(s..s + 8) {
                px[o..o + 8].copy_from_slice(src);
            }
        }
    }
    Pic::new(640, 400, px)
}

fn flip(p: &Pic) -> Pic {
    let mut px = vec![0u8; p.w * p.h];
    for y in 0..p.h {
        for x in 0..p.w {
            px[y * p.w + x] = p.px[y * p.w + (p.w - 1 - x)];
        }
    }
    Pic::new(p.w, p.h, px)
}

/// 프레임 f 를 48×1280 세로 띠에서
fn frame_strip(mut d: Vec<u8>) -> Pic {
    // 물건 그림 (깃발 등, PMAPOBJ 189~191) 은 쓰지 않는 장을 한 색 (31) 으로 꽉 채워 둠 → 빈 장으로 (안 그리면 검은 네모)
    for fr in d.chunks_mut(48 * 64) {
        if fr.len() == 48 * 64 && fr[0] != 0 && fr.iter().all(|&c| c == fr[0]) {
            fr.fill(0);
        }
    }
    Pic::new(48, 1280, d)
}

impl Story {
    /// 장면 그림 적재. 반환: 새 팔레트
    pub fn load_map<A: Assets>(&mut self, packs: &mut Packs, assets: &mut A, mode: i32, v: i32) -> Result<Option<Palette>, Pending> {
        let idx = match mode {
            0 => v,
            1 => v + 0x72,
            _ => v + 0x28,
        } as usize;
        let img = packs.get(assets, "MMAP.E5", idx)?;
        let pal = packs.get(assets, "PMPALET.E5", idx)?;
        if mode == 2 {
            if let Some(pm) = packs.get(assets, "PMAP.E5", v as usize)? {
                self.map_w = u16::from_le_bytes([pm[8], pm[9]]) as i32;
            }
        }
        self.bg = img.map(|d| if mode == 2 { untile(&d) } else { Pic::new(640, 400, d) });
        self.actors.clear();
        self.markers.clear();
        self.caption.clear();
        self.card = None;
        Ok(pal.map(|p| palette::from_bytes(&p)))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn place<A: Assets>(&mut self, packs: &mut Packs, assets: &mut A, id: usize, sprite: u16, x: i32, y: i32, dir: i32, pose: i32) -> Result<(), Pending> {
        let images = match self.sprites.get(&sprite) {
            Some(i) => i.clone(),
            None => {
                let front = packs.get(assets, "PMAPOBJ.E5", sprite as usize * 2)?.unwrap_or_default();
                let back = packs.get(assets, "PMAPOBJ.E5", sprite as usize * 2 + 1)?.unwrap_or_default();
                let (f, b) = (frame_strip(front), frame_strip(back));
                let imgs = Rc::new([b.clone(), flip(&f), f, flip(&b)]);
                self.sprites.insert(sprite, imgs.clone());
                imgs
            }
        };
        let d = if (0..4).contains(&dir) { dir } else { 0 };
        self.actors.retain(|a| a.id != id);
        self.actors.push(Actor { id, x: x as f32, y: y as f32, dir: d, pose: pose.clamp(0, 19), target: None, end_dir: d, step: 0, sprite, images });
        Ok(())
    }

    pub fn walk(&mut self, id: usize, x: i32, y: i32, dir: i32) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.id == id) {
            a.target = Some((x as f32, y as f32));
            a.end_dir = if (0..4).contains(&dir) { dir } else { 0 };
            a.pose = 0;
        }
    }

    pub fn turn(&mut self, id: usize, dir: i32) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.id == id) {
            a.target = None;
            if (0..4).contains(&dir) {
                a.dir = dir;
            }
        }
    }

    pub fn pose(&mut self, id: usize, pose: i32) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.id == id) {
            a.target = None;
            a.pose = pose.clamp(0, 19);
        }
    }

    pub fn moving(&self) -> bool {
        self.actors.iter().any(|a| a.target.is_some())
    }

    pub fn update(&mut self) {
        self.title_timer = self.title_timer.saturating_sub(1);
        const SPEED: f32 = 0.34;
        for a in &mut self.actors {
            if let Some((tx, ty)) = a.target {
                // 원작은 칸 단위로 가로·세로 축을 따라 걷고, 걷는 쪽을 바라봄 (스크립트 통계: x+ 1, x− 3, y+ 2, y− 0).
                // 다 걸으면 스크립트가 정한 방향으로 돌아섬
                let (dx, dy) = (tx - a.x, ty - a.y);
                a.step += 1;
                if dx.abs() > 0.001 {
                    a.dir = if dx > 0.0 { 1 } else { 3 };
                    a.x += dx.signum() * SPEED.min(dx.abs());
                } else if dy.abs() > 0.001 {
                    a.dir = if dy > 0.0 { 2 } else { 0 };
                    a.y += dy.signum() * SPEED.min(dy.abs());
                } else {
                    a.x = tx;
                    a.y = ty;
                    a.target = None;
                    a.step = 0;
                    a.dir = a.end_dir;
                }
            }
        }
    }

    pub fn show_narration(&mut self, lines: Vec<String>) {
        let wrapped = wrap_lines(&lines, 320);
        self.pages = wrapped
            .chunks(6)
            .map(|c| Page { person: None, face: None, name: String::new(), lines: c.to_vec() })
            .collect();
        if self.pages.is_empty() {
            self.pages.push(Page { person: None, face: None, name: String::new(), lines: Vec::new() });
        }
        self.faces.clear();
        self.page_cells.clear();
        self.face = None;
        self.page = 0;
        self.narration = true;
    }

    pub fn show_dialog<A: Assets>(&mut self, packs: &mut Packs, assets: &mut A, pages: Vec<Page>) -> Result<(), Pending> {
        let pages = wrap_dialog_pages(pages, self.narration);
        // 얼굴 미리 받기
        for p in &pages {
            if let Some(f) = p.face {
                packs.get(assets, "FACE.E5", f as usize)?;
            }
        }
        self.faces = pages.iter().map(|p| p.face.and_then(|f| packs.get(assets, "FACE.E5", f as usize).ok().flatten()).map(|d| Pic::new(64, 80, d))).collect();
        self.page_cells.clear();
        self.pages = pages;
        self.page = 0;
        self.open_page(packs, assets);
        Ok(())
    }

    fn open_page<A: Assets>(&mut self, packs: &mut Packs, assets: &mut A) {
        let Some(p) = self.pages.get(self.page) else { return };
        self.face = match self.faces.get(self.page) {
            Some(f) => f.clone(),
            None => p.face.and_then(|f| packs.get(assets, "FACE.E5", f as usize).ok().flatten()).map(|d| Pic::new(64, 80, d)),
        };
        // 말하는 사람이 바뀌면 창이 좌우를 오간다 (조조는 항상 왼쪽)
        if p.person != self.last_speaker {
            self.left = !self.left;
            self.last_speaker = p.person;
        }
        if p.person == Some(0) {
            self.left = true;
        }
    }

    /// 다음 쪽. 끝이면 true
    pub fn next_page(&mut self) -> bool {
        self.page += 1;
        if self.page >= self.pages.len() {
            self.pages.clear();
            self.faces.clear();
            self.page_cells.clear();
            self.face = None;
            self.narration = false;
            return true;
        }
        // 쪽마다 그 사람 얼굴, 전투면 말풍선도 그 부대로
        self.face = self.faces.get(self.page).cloned().flatten();
        if let Some(&pc) = self.page_cells.get(self.page) {
            self.speaker_cell = pc.map(|c| c.0);
            self.speaker_y = pc.map(|c| c.1);
        }
        let p = &self.pages[self.page];
        if p.person != self.last_speaker {
            self.left = !self.left;
            self.last_speaker = p.person;
        }
        if p.person == Some(0) {
            self.left = true;
        }
        false
    }

    /// 선택지 고르기 → 1부터
    pub fn choose(&mut self, inp: &Input) -> Option<i32> {
        let n = self.choices.len().max(1);
        if inp.pressed & super::key::DOWN != 0 {
            self.choice_sel = (self.choice_sel + 1) % n;
        }
        if inp.pressed & super::key::UP != 0 {
            self.choice_sel = (self.choice_sel + n - 1) % n;
        }
        let (x0, y0, w) = self.choice_box();
        if let Some((mx, my)) = inp.mouse {
            if mx >= x0 && mx < x0 + w && my >= y0 + 12 && my < y0 + 12 + n as i32 * 24 {
                self.choice_sel = ((my - y0 - 12) / 24) as usize;
            }
        }
        if inp.pressed & super::key::DECIDE != 0 {
            return Some(self.choice_sel as i32 + 1);
        }
        None
    }

    fn choice_box(&self) -> (i32, i32, i32) {
        let n = self.choices.len();
        let max_c = self.choices.iter().enumerate().map(|(i, c)| text_width(&format!("{}. {c}", i + 1))).max().unwrap_or(0);
        let w = (max_c + 32).clamp(360, 608);
        (320 - w / 2, 200 - n as i32 * 12, w)
    }

    pub fn screen_pos(&self, x: f32, y: f32) -> (i32, i32) {
        let sx = (x - y) * 8.0 - 8.0 + (self.map_w * 4) as f32 - self.scroll.0 as f32 * 8.0;
        let sy = (x + y) * 4.0 - (self.scroll.1 * 8 - 8) as f32;
        (sx as i32, sy as i32 + 40)
    }

    pub fn render(&mut self, scr: &mut Screen, font: Option<&Font>, tick: u32) {
        scr.clear(0);
        if let Some(m) = &self.big_card {
            // 큰 글자 층 (원작 FUN_004212a8 2·1 칸 밀어 0x18·0x15, 위 0x12) — 화면 위 40 아래 가운데
            scr.big_text(m, 320 - m.w / 2, (40 + 480) / 2 - m.h / 2, &[(2, 0x18), (1, 0x15), (0, 0x12)]);
            return;
        }
        if let Some(bg) = &self.bg {
            scr.blit(bg, 0, 40, None);
        }
        let mut order: Vec<usize> = (0..self.actors.len()).collect();
        order.sort_by(|&a, &b| {
            let (pa, pb) = (&self.actors[a], &self.actors[b]);
            (pa.x + pa.y).partial_cmp(&(pb.x + pb.y)).unwrap_or(std::cmp::Ordering::Equal)
        });
        for i in order {
            let a = &self.actors[i];
            let (sx, sy) = self.screen_pos(a.x, a.y);
            let frame = if a.target.is_some() { [1, 0, 2, 0][((a.step / 4) % 4) as usize] } else { a.pose };
            let img = &a.images[a.dir as usize & 3];
            scr.blit_rect(img, 0, frame * 64, 48, 64, sx, sy - 64, Some(0));
        }
        // 위아래 띠
        scr.fill(0, 0, 640, 40, 0);
        scr.fill(0, 440, 640, 40, 0);
        self.render_overlay(scr, font, tick);
    }

    /// 창들만 (대화/해설/선택지/자막/표식)
    pub fn render_overlay(&mut self, scr: &mut Screen, font: Option<&Font>, tick: u32) {
        if let Some(f) = font {
            for (_, x, y, face, name) in &self.markers {
                let (x, y) = (*x, *y + 40);
                frame_box(scr, x - 36, y - 44, 72, 104);
                if let Some(face) = face {
                    scr.blit(face, x - 32, y - 40, None);
                }
                draw_text(scr, f, x - name.chars().count() as i32 * 8, y + 42, name, TEXT);
            }
            if !self.caption.is_empty() {
                let h = self.caption.len() as i32 * 18 + 12;
                let cy = (436 - h).max(44);
                frame_box(scr, 40, cy, 560, h);
                for (i, l) in self.caption.iter().enumerate() {
                    draw_text(scr, f, 56, cy + 6 + i as i32 * 18, l, TEXT);
                }
            }
            if self.title_timer > 0 {
                if !self.chapter_name.is_empty() {
                    draw_text(scr, f, 16, 12, &self.chapter_name, 251);
                }
                if !self.place_name.is_empty() {
                    draw_text(scr, f, 624 - self.place_name.chars().count() as i32 * 16, 12, &self.place_name, 18);
                }
            }
            if let Some(c) = &self.card {
                // 원작 FUN_00431a4d: 가운데 (이야기 y 160), 폭 = 글자 수에 맞춘 32 단위, 높이 48, 글자 0xAC
                let n = encoding_rs::EUC_KR.encode(c).0.len();
                let chars = n.div_ceil(2);
                let (units, pad) = if chars % 2 == 0 { ((chars / 2 + 1).max(2), 16) } else { ((chars / 2 + 2).max(2), 24) };
                let x = 320 - units as i32 * 16;
                frame_box(scr, x, 160, units as i32 * 32, 48);
                draw_text(scr, f, x + pad, 176, c, 0xAC);
            }
            if let Some(p) = self.pages.get(self.page) {
                if self.narration {
                    let h = 144;
                    frame_box(scr, 144, 240 - h / 2, 352, h);
                    for (i, l) in p.lines.iter().enumerate() {
                        draw_text(scr, f, 160, 240 - h / 2 + 16 + i as i32 * 20, l, TEXT);
                    }
                } else {
                    self.draw_window(scr, f, p, tick);
                }
            }
            if !self.choices.is_empty() {
                let n = self.choices.len();
                let (x0, y0, w) = self.choice_box();
                frame_box(scr, x0, y0, w, n as i32 * 24 + 24);
                for (i, c) in self.choices.iter().enumerate() {
                    let y = y0 + 12 + i as i32 * 24;
                    if i == self.choice_sel {
                        scr.fill(x0 + 8, y, w - 16, 22, 24);
                    }
                    draw_text(scr, f, x0 + 16, y + 3, &format!("{}. {c}", i + 1), TEXT);
                }
            }
        }
    }

    /// 전투 말풍선 자리 (원작 FUN_0042efde): 창 (x, y), 화살표 (x, y, 방향 0 아래쪽 창/1 왼쪽 창/2 위쪽 창/3 오른쪽 창)
    /// 화면 13×10 칸 기준. 부대가 왼쪽·오른쪽 끝 2칸이면 옆에, 아니면 위·아래에 붙임
    fn bubble_pos(&self) -> Option<(i32, i32, i32, i32, u8)> {
        let (cx, cy) = self.speaker_cell?;
        let (sx, sy) = (cx * 48 - self.cam.0, cy * 48 - self.cam.1);
        let (vw, vh) = (640, 480);
        if !(0..vw).contains(&sx) || !(0..vh).contains(&sy) {
            return None;
        }
        let (cols, half_rows) = (vw / 48, vh / 48 / 2);
        if sx < 2 * 48 || sx >= (cols - 2) * 48 {
            let (bx, ax, dir) = if sx < 2 * 48 { (sx + 48 + 16, sx + 48, 3) } else { (sx - 0x1d0, sx - 16, 1) };
            let by = if sy < half_rows * 48 { sy + 8 } else { sy + 48 - 0x68 };
            Some((bx, by, ax, sy + 16, dir))
        } else {
            let bx = if sx < 0xd0 {
                sx - 48 + 8
            } else if sx + 48 + 0xd0 < vw {
                sx - 0xc0
            } else {
                (cols - 1) * 48 - 0x1c8
            };
            if sy < half_rows * 48 {
                Some((bx, sy + 48 + 16, sx + 16, sy + 48, 0))
            } else {
                Some((bx, sy - 0x70, sx + 16, sy - 16, 2))
            }
        }
    }

    fn draw_window(&self, scr: &mut Screen, f: &Font, p: &Page, tick: u32) {
        // 원작: 448×96, 왼쪽 x=16 (얼굴 왼쪽) / 오른쪽 x=176 (얼굴 오른쪽). 말하는 인물이 위쪽이면 창은 아래 (y=318), 아니면 위 (y=56)
        // 이야기 장면 기준 (원작 FUN_0042b0c8 → 인물 +0x20 = 발 − 64, 그림 위끝): 위끝 > (480 − 40) / 2 = 220 이면 아래쪽 인물
        let speaker_low = if let Some(y) = self.speaker_y { y > 240 } else { p.person.and_then(|id| self.actors.iter().find(|a| a.id == id)).map(|a| self.screen_pos(a.x, a.y).1 - 64 > 220).unwrap_or(false) };
        let bubble = self.bubble_pos();
        let (x, y) = match bubble {
            Some((bx, by, ..)) => (bx, by),
            None => (if self.left { 16 } else { 176 }, if speaker_low { 56 } else { 318 }),
        };
        // 이야기 장면: 말하는 인물 머리 옆 말풍선 표시 (원작 FUN_0042fa65 → FUN_0042b139: 인물 방향 0·1 은 MARK 0x840 을
        // 그림 왼쪽 +40, 2·3 은 0xA80 을 −16, 그림 위끝 −16 에 24×24)
        if bubble.is_none() && self.speaker_y.is_none() {
            if let Some(a) = p.person.and_then(|id| self.actors.iter().find(|a| a.id == id)) {
                let (sx, sy) = self.screen_pos(a.x, a.y);
                let (off, mx) = if a.dir < 2 { (0x840, sx + 40) } else { (0xA80, sx - 16) };
                let my = sy - 64 - 16;
                if let Some(m) = self.mark.get(off..off + 576) {
                    for (k, &c) in m.iter().enumerate() {
                        if c != 0 {
                            scr.fill(mx + (k % 24) as i32, my + (k / 24) as i32, 1, 1, c);
                        }
                    }
                }
            }
        }
        frame_box(scr, x, y, 448, 96);
        let has_face = self.face.is_some() || p.face.is_some();
        let (fx, tx) = if !has_face {
            (x + 8, x + 0x18)
        } else if self.left {
            (x + 8, x + 0x70)
        } else {
            (x + 0x178, x + 0x20)
        };
        if let Some(face) = &self.face {
            scr.blit(face, fx, y + 8, None);
        }
        draw_text(scr, f, tx - 0x10, y + 6, &p.name, NAME);
        for (i, l) in p.lines.iter().take(4).enumerate() {
            draw_text(scr, f, tx, y + 0x1A + i as i32 * 16, l, TEXT);
        }
        // 다음 표시
        if (tick / 8) % 2 == 0 {
            scr.fill(x + 448 - 20, y + 96 - 14, 8, 6, 251);
        }
        // 말풍선 화살표 (세로 그림: 2 그대로·0 위아래 뒤집기 / 가로 그림: 3 그대로·1 좌우 뒤집기)
        if let (Some((_, _, ax, ay, dir)), Some(ar)) = (bubble, &self.arrows) {
            let src = if dir % 2 == 0 { &ar.0 } else { &ar.1 };
            for yy in 0..16 {
                for xx in 0..16 {
                    let (u, v) = match dir {
                        0 => (xx, 15 - yy),
                        1 => (15 - xx, yy),
                        _ => (xx, yy),
                    };
                    let c = src.get((v * 16 + u) as usize).copied().unwrap_or(0);
                    if c != 0 {
                        scr.fill(ax + xx, ay + yy, 1, 1, c);
                    }
                }
            }
        }
    }
}

/// 창 (원작 FUN_004752f2): 32×48 무늬를 깔고, 오른쪽·아래 3px 그림자(0x83,0x85,0x87), 위·왼쪽 1px 선(0x80)
pub fn frame_box(scr: &mut Screen, x: i32, y: i32, w: i32, h: i32) {
    match scr.window_tex.take() {
        Some(t) => {
            let mut ty = y;
            while ty < y + h {
                let mut tx = x;
                while tx < x + w {
                    scr.blit_rect(&t, 0, 0, (x + w - tx).min(32), (y + h - ty).min(48), tx, ty, None);
                    tx += 32;
                }
                ty += 48;
            }
            scr.window_tex = Some(t);
        }
        None => scr.fill(x, y, w, h, 30),
    }
    for k in 0..3 {
        let c = 0x83 + k as u8 * 2;
        scr.fill(x + k, y + h + k, w, 1, c);
        scr.fill(x + w + k, y + k, 1, h + 2, c);
    }
    scr.fill(x, y - 1, w, 1, 0x80);
    scr.fill(x - 1, y - 1, 1, h + 1, 0x80);
}

/// 창 글자 색 (원작 0x1f = 검정), 이름 색 (진한 빨강)
pub const TEXT: u8 = 0x1F;
pub const NAME: u8 = 62;

/// 글자 그리기 (EUC-KR). col = 팔레트 번호 (창 글자색이 아니면 그림자)
/// k 배 크게 쓴 글 (테두리 col_edge)
pub fn draw_text_big(scr: &mut Screen, f: &Font, x: i32, y: i32, s: &str, k: i32, col: u8, col_edge: u8) {
    let (b, _, _) = encoding_rs::EUC_KR.encode(s);
    for (dx, dy, c) in [(-2, 0, col_edge), (2, 0, col_edge), (0, -2, col_edge), (0, 2, col_edge), (0, 0, col)] {
        let mut cx = x;
        for code in font::codes(&b) {
            if let Some((w, rows)) = f.glyph(code) {
                for (r, bits) in rows.iter().enumerate() {
                    for bx in 0..w {
                        if bits & (0x8000 >> bx) != 0 {
                            scr.fill(cx + bx * k + dx, y + r as i32 * k + dy, k, k, c);
                        }
                    }
                }
                cx += w * k;
            } else {
                cx += if code >= 0x100 { 16 * k } else { 8 * k };
            }
        }
    }
}

fn char_width(c: char) -> i32 {
    match c {
        '−' | '\n' | '\r' | '\t' => 8,
        c if c.is_ascii() => 8,
        _ => 16,
    }
}

/// 글자 폭 (영숫자 8, 전각·한글 16)
pub fn text_width(s: &str) -> i32 {
    s.chars().map(char_width).sum()
}

fn is_closing_punct(c: char) -> bool {
    matches!(c, '.' | ',' | '!' | '?' | ':' | ';' | ')' | ']' | '}' | '。' | '，' | '！' | '？' | '…' | '』' | '」' | '】' | '〉' | '》')
}

fn ends_sentence(s: &str) -> bool {
    s.trim_end()
        .chars()
        .last()
        .is_some_and(|c| matches!(c, '.' | '!' | '?' | '。' | '！' | '？' | '…' | '~' | ':' | ')' | '"' | '\'' | '』' | '」' | '】'))
}

fn collapse_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_sp = false;
    for c in s.trim().chars() {
        let sp = c == ' ' || c == '\u{3000}';
        if sp {
            if !prev_sp {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
        prev_sp = sp;
    }
    out
}

/// 대화·해설·자막 줄바꿈: 이미 모든 줄이 max_w 이하면 원문 줄바꿈을 그대로 유지하고,
/// 넘치는 줄이 있을 때만 어절(공백)·문장부호 금칙에 맞춰 max_w 안으로 자동 줄바꿈
pub fn wrap_lines(lines: &[String], max_w: i32) -> Vec<String> {
    if lines.iter().all(|l| text_width(l) <= max_w) {
        return lines.to_vec();
    }
    let mut paras: Vec<String> = Vec::new();
    let mut join_next = false;
    for raw in lines {
        let clean = collapse_spaces(raw);
        if clean.is_empty() {
            join_next = false;
            continue;
        }
        let was_long = text_width(raw) > max_w;
        if join_next {
            if let Some(last) = paras.last_mut() {
                last.push(' ');
                last.push_str(&clean);
            }
        } else {
            paras.push(clean);
        }
        join_next = was_long && !ends_sentence(raw);
    }

    let mut out = Vec::new();
    for para in paras {
        if text_width(&para) <= max_w {
            out.push(para);
            continue;
        }
        let mut cur = String::new();
        let mut cur_w = 0;
        for ch in para.chars() {
            if cur.is_empty() && ch == ' ' {
                continue;
            }
            let cw = char_width(ch);
            if cur_w + cw > max_w && !cur.is_empty() {
                if ch == ' ' {
                    out.push(std::mem::take(&mut cur));
                    cur_w = 0;
                    continue;
                }
                let sp_split = cur.rfind(' ').filter(|&idx| text_width(&cur[..idx]) >= max_w / 3);
                if let Some(idx) = sp_split {
                    let head = cur[..idx].trim_end().to_string();
                    let tail = cur[idx + 1..].trim_start().to_string();
                    out.push(head);
                    cur = tail;
                    cur.push(ch);
                    cur_w = text_width(&cur);
                } else if is_closing_punct(ch) && cur.chars().count() >= 2 {
                    let prev = cur.pop().unwrap();
                    out.push(std::mem::take(&mut cur));
                    cur.push(prev);
                    cur.push(ch);
                    cur_w = text_width(&cur);
                } else {
                    out.push(std::mem::take(&mut cur));
                    cur.push(ch);
                    cur_w = cw;
                }
            } else {
                cur.push(ch);
                cur_w += cw;
            }
        }
        if !cur.trim().is_empty() {
            out.push(cur.trim_end().to_string());
        }
    }
    out
}

pub fn wrap_dialog_pages(pages: Vec<Page>, narration: bool) -> Vec<Page> {
    let mut out = Vec::with_capacity(pages.len());
    for p in pages {
        let (max_w, max_lines) = if narration {
            (320, 6)
        } else if p.face.is_some() || p.person.is_some() {
            (320, 4)
        } else {
            (384, 4)
        };
        let wrapped = wrap_lines(&p.lines, max_w);
        if wrapped.is_empty() {
            out.push(p);
        } else {
            for chunk in wrapped.chunks(max_lines) {
                out.push(Page {
                    person: p.person,
                    face: p.face,
                    name: p.name.clone(),
                    lines: chunk.to_vec(),
                });
            }
        }
    }
    out
}

fn draw_text_fx(scr: &mut Screen, f: &Font, x: i32, y: i32, s: &str, col: u8, fx: Option<(u8, u8)>) {
    let mut cx = x;
    for raw in s.chars() {
        let ch = match raw {
            '−' => '-',
            '\n' | '\r' | '\t' => ' ',
            c => c,
        };
        if ch == ' ' || ch == '\u{3000}' {
            cx += if ch == ' ' { 8 } else { 16 };
            continue;
        }
        let code = if ch.is_ascii() {
            Some(ch as u16)
        } else {
            let mut buf = [0u8; 4];
            let (b, _, had_err) = encoding_rs::EUC_KR.encode(ch.encode_utf8(&mut buf));
            if !had_err && b.len() == 2 {
                Some(((b[0] as u16) << 8) | b[1] as u16)
            } else {
                None
            }
        };
        let Some((w, rows)) = code.and_then(|c| f.glyph(c)) else {
            cx += if ch.is_ascii() { 8 } else { 16 };
            continue;
        };
        let id = scr.text_begin(cx, y, w, ch, col, fx);
        if let Some((2, edge)) = fx {
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                for (r, bits) in rows.iter().enumerate() {
                    for bx in 0..w {
                        if bits & (0x8000 >> bx) != 0 {
                            scr.text_px(id, cx + bx + dx, y + r as i32 + dy, edge);
                        }
                    }
                }
            }
        }
        for (r, bits) in rows.iter().enumerate() {
            for bx in 0..w {
                if bits & (0x8000 >> bx) != 0 {
                    let (px, py) = (cx + bx, y + r as i32);
                    if let Some((1, scol)) = fx {
                        scr.text_px(id, px + 1, py + 1, scol);
                    }
                    scr.text_px(id, px, py, col);
                }
            }
        }
        cx += w;
    }
}

pub fn draw_text(scr: &mut Screen, f: &Font, x: i32, y: i32, s: &str, col: u8) {
    // 어두운 맵·상단 제목 띠 위 밝은 글자색만 그림자 사용 (밝은 대화상자 위 회색·파랑·빨강·남색 글자에 검은 그림자가 겹치지 않게)
    let shadow = matches!(col, 0x12 | 251 | 0x45);
    draw_text_fx(scr, f, x, y, s, col, shadow.then_some((1, 31)));
}

/// 외곽선 글자 (원작 FUN_004110a1(1): 단일 글자로 기록해 선명한 글자 모드에서도 겹쳐 번지지 않게 함)
pub fn draw_text_outlined(scr: &mut Screen, f: &Font, x: i32, y: i32, s: &str, col: u8, edge: u8) {
    draw_text_fx(scr, f, x, y, s, col, Some((2, edge)));
}
