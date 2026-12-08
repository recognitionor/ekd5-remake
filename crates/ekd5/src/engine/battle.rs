//! 전투 (S_xx.EEX). 맵: HMnn.E5 (48×48 칸 그림을 칸 순서로 이어 붙인 8비트), 지형 HEXZMAP[n] (머리 2바이트 = 가로/세로 픽셀÷16, 이어서 칸마다 지형 번호),
//! 팔레트 SPALET[n]. 부대 그림 UNIT_MOV[i] (48×48 × 11프레임: 0-1 아래, 2-3 위, 4-5 옆, 9-10 지침), i = 그룹×3 + 진영 (원작 FUN_00441da9 / FUN_00406ce7 / FUN_00406e15).
//! 직업 표 DATA.E5[3] (27바이트: 이동력, 이동 종류, 능력 성장 5, HP 등급, MP 등급, 장비 가능 18),
//! 지형 표 DATA.E5[4] (이동 종류마다 60바이트: 지형 효과 30 (10 = 100%), 이동 비용 30 (0xFF = 못 감)).
//! 공격/피해 공식과 적 행동은 원작 분석 전이라 단순화한 것이다.

use super::screen::{Pic, Screen};
use super::story::{self, draw_text, frame_box};
use super::{key, Input};
use crate::font::Font;
use crate::officer::Officer;
use crate::strategy::{self, status, Effect, Strategy};
use std::collections::VecDeque;
use std::rc::Rc;

pub const CELL: i32 = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Side {
    Player,
    Ally,
    Enemy,
}

impl Side {
    /// 부대 그림 진영 번호 (0 적 빨강, 1 우군 주황, 2 아군 파랑)
    /// 그림 색 (원작 FUN_00441da9: 부대 +5 진영 = 조조군 0, 우군 1, 적 2)
    fn color(self) -> usize {
        match self {
            Side::Player => 0,
            Side::Ally => 1,
            Side::Enemy => 2,
        }
    }
    pub fn hostile(self, o: Side) -> bool {
        (self == Side::Enemy) != (o == Side::Enemy)
    }
}

fn three() -> u8 {
    3
}

/// 날씨 표 (원작 0x498930): 기후 5종 × 6칸. 0 맑음 1 흐림 2 비 3 호우 4 눈
pub const WEATHER: [[u8; 6]; 5] = [[0, 0, 0, 1, 2, 3], [0, 0, 0, 0, 1, 2], [0, 1, 2, 2, 3, 3], [0, 0, 1, 1, 4, 4], [0, 1, 4, 4, 4, 4]];
/// 위 정보 띠 높이 — 카메라가 이만큼 맵 위로 더 올라갈 수 있어 맨 윗줄 부대가 띠에 가리지 않음
/// (원작은 도구 막대가 맵 창 밖에 따로 있음)
pub const TOP_BAR: i32 = 24;
pub const WEATHER_NAME: [&str; 5] = ["맑음", "흐림", "비", "호우", "눈"];
/// 날씨 그림 자리 (위 띠 안, [메뉴] 왼쪽 — 216×50 을 80×18 로 줄임)
pub const WEATHER_WIN: (i32, i32, i32, i32) = (480, 3, 80, 18);
/// 책략·도구 목록 한 화면 최대 줄 수 및 줄 높이
const LIST_VIS: usize = 12;
const LIST_ROW_H: i32 = 24;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PopupPick {
    None,
    Row(usize),
    Close,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Unit {
    pub person: usize,
    pub side: Side,
    pub x: i32,
    pub y: i32,
    /// 그리기 위치 (픽셀, 이동 중 보간)
    pub px: f32,
    pub py: f32,
    pub path: VecDeque<(i32, i32)>,
    /// 0 아래, 1 위, 2 왼쪽, 3 오른쪽
    pub dir: u8,
    pub hp: i32,
    pub max_hp: i32,
    pub level: i32,
    pub job: u8,
    /// 능력 (원작 장수 기록)
    pub off: Officer,
    pub mp: i32,
    /// 능력 상태 (3 = 보통, <3 ×0.7, ≥4 ×1.2) — 원작 부대 +0x18..
    pub state: [u8; 5],
    /// 이동 상태 (원작 +0x1d, 3 보통 / 3 미만 이동력 −1 / 4 이상 +2 — FUN_004418b0)
    #[serde(default = "three")]
    pub mv_state: u8,
    /// 상태이상 비트 (독 2, 혼란 4, 마비 8, 봉책 0x10)
    pub status: u8,
    pub acted: bool,
    pub visible: bool,
    /// 퇴각·퇴장을 마침 (원작 부대 상태 3·4). 아직 안 나온 부대와 구별
    #[serde(default)]
    pub gone: bool,
    /// 스크립트 AI (원작 표 0x498bf8 → 내부 모드, Battle::ai_mode): 0 이동 범위 안 적만 공격(없으면 제자리), 1 다가가 공격, 2 제자리 고수,
    /// 3 장수 쪽으로, 4 지점으로 (도착하면 0), 5 장수 따라가기 (공격 안 함), 6 지점으로 (공격 안 함, 도착하면 0)
    pub ai: u8,
    /// AI 3·5 의 대상 장수
    pub ai_person: Option<usize>,
    pub ai_target: Option<(i32, i32)>,
    #[serde(skip)]
    pub sprite: Option<Rc<Pic>>,
    /// 공격 그림 (UNIT_ATK 64×64×12: 아래 0-3, 위 4-7, 옆 8-11), 특수 (UNIT_SPC 48×48×5: 막기 0-2, 맞음 3, 승리 4)
    #[serde(skip)]
    pub atk: Option<Rc<Pic>>,
    #[serde(skip)]
    pub spc: Option<Rc<Pic>>,
    pub sprite_idx: usize,
    pub pose: Option<u8>,
    pub fade: u8,
    /// 떠나는 연출 (종류 0 퇴각 / 1 퇴장 / 2 사망, 진행 틱) — 원작 FUN_00443b0b
    pub leave: Option<(u8, u32)>,
    /// 스크립트 동작 (op50, 원작 FUN_0045976f 의 1..12) 과 남은 틱 — 잠깐 보여주고 원래 그림으로
    pub motion: Option<(u8, u32)>,
    /// 솟아오르며 나타나기 (원작 FUN_004590ce 의 특수 등장: 위에서부터 4줄씩 12단위) 진행 틱
    #[serde(default)]
    pub appear: Option<u32>,
    /// 제3 세력 (원작 편 3: 적군 목록 인자 1 — 움직임·공격은 적군과 같고, 진영 조건 2 = 적군만 / 3 = 제3 세력만 / 5 = 둘 다로 갈림)
    #[serde(default)]
    pub third: bool,
    /// 스크립트 이동 뒤 바라볼 방향 (원작 FUN_0045b467 인자 4)
    #[serde(default)]
    pub end_dir: Option<u8>,
}

impl Unit {
    /// 원작 진영 번호 (0 조조군, 1 우군, 2 적군, 3 제3 세력)
    pub fn camp(&self) -> i32 {
        match self.side {
            Side::Player => 0,
            Side::Ally => 1,
            Side::Enemy if self.third => 3,
            Side::Enemy => 2,
        }
    }

    /// 대본 진영 조건 (원작 FUN_0044e93d): 0..3 그 진영, 4 조조군·우군, 5 적군·제3 세력, 그 밖 모두
    pub fn in_camp(&self, k: i32) -> bool {
        let c = self.camp();
        match k {
            0..=3 => c == k,
            4 => c <= 1,
            5 => c >= 2,
            _ => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeploySlot {
    pub sortie_idx: usize,
    pub x: i32,
    pub y: i32,
    pub dir: u8,
    pub hidden: bool,
    pub fixed: bool,
    pub default_person: Option<usize>,
    pub cur_person: Option<usize>,
}

/// 전투 단계
#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// 스크립트 진행 중 (입력 없음)
    Script,
    /// 전투 시작 전 출진 부대 위치 직접 배치 (고정 장수 제외 자유 교체·기본 배치·랜덤 배치)
    Deploy,
    PlayerIdle,
    Selected { unit: usize, cells: Vec<(i32, i32)> },
    /// 조작할 수 없는 부대(적·우군·행동을 마친 아군)의 이동 범위 보기 (원작 FUN_0043f648: 누르면 범위를 칠하고 다음 누름에 닫음)
    Peek { unit: usize, cells: Vec<(i32, i32)> },
    Moving { unit: usize, from: (i32, i32) },
    Menu { unit: usize, from: (i32, i32) },
    Targeting { unit: usize, from: (i32, i32), cells: Vec<(i32, i32)> },
    Attack { unit: usize, target: usize, t: u32 },
    /// 책략 고르기
    StratList { unit: usize, from: (i32, i32), list: Vec<u8> },
    StratTarget { unit: usize, from: (i32, i32), sid: u8, cells: Vec<(i32, i32)> },
    /// 책략 시전 연출
    Cast { unit: usize, sid: u8, cell: (i32, i32), t: u32 },
    /// 도구 고르기 (소지품 번호들)
    ToolList { unit: usize, from: (i32, i32), list: Vec<usize> },
    ToolTarget { unit: usize, from: (i32, i32), inv: usize, cells: Vec<(i32, i32)> },
    /// 도구 쓰기 연출 (원작 FUN_0041ecb2): 아이템을 들고 (5단위) → SE41, 머리 위로 (10단위) → 상대에게 스며듦 (16단위) → 효과·HP 창
    ToolUse { unit: usize, target: usize, inv: usize, t: u32 },
    /// 인수 승급 연출 (원작 FUN_0041fa2b): 돌기 → 밝아짐 → 새 병과로 어두워짐 → 알림
    Promote { unit: usize, target: usize, t: u32 },
    Ai { side: Side, idx: usize, stage: u8 },
    /// 원작 전투 메뉴 (0 메뉴, 1 장수 일람, 2 소유 아이템, 3 지형 정보, 4 승리 조건, 5 전투 보상) — 목록과 줄별 부대
    Sys { kind: u8, list: Box<super::ui::ListBox>, units: Vec<usize> },
    TurnBanner { t: u32, side: Side },
    Over { won: bool, t: u32 },
}

/// 연출이 끝난 뒤 그 부대에 적용할 상태 변화 (원작은 연출 다음에 값을 바꿈)
#[derive(Clone, Debug)]
pub struct FxEffect {
    pub u: usize,
    pub set: u8,
    pub clear: u8,
    pub stat: Option<(usize, u8)>,
}

/// 피해·회복 창: 값이 다섯 번에 나눠 바뀜
/// 레벨업 연출 (원작 FUN_00407758): 돌기 18틱, 그다음 알림 창마다 (메시지 속도 +1)×10 틱 (FUN_00431a4d)
#[derive(Clone)]
pub struct LvUp {
    pub u: usize,
    pub msgs: VecDeque<String>,
    pub t: u32,
}

/// 장비 레벨업 연출 (원작 FUN_004087df): 부대, 칸 (0 무기 1 방어구), 아이템, 새 레벨, 틱
#[derive(Clone, Copy)]
pub struct GearUp {
    pub u: usize,
    pub slot: u8,
    pub id: u8,
    pub lv: u8,
    pub t: u32,
}

impl GearUp {
    /// 동작이 끝나고 "… 레벨 업!" 알림이 뜨는 틱 (무기: 돌기 15 + 휘두르기 2번 24 / 방어구: 돌기 15 + 막기 12 + 3 + 막기 12)
    fn msg_at(&self) -> u32 {
        if self.slot == 0 { 39 } else { 42 }
    }
    /// 결과 창이 뜨는 틱 (알림 60틱 뒤), 끝 (10단위 + 4초)
    fn win_at(&self) -> u32 {
        self.msg_at() + 60
    }
    fn end_at(&self) -> u32 {
        self.win_at() + 135
    }
}

/// 받침이 있나 (마지막 글자)
// 인수 승급 연출 시간 (틱): 돌기 27, 밝아짐·어두워짐 16단위씩
const PROMO_SPIN: u32 = 27;
const PROMO_SWAP: u32 = PROMO_SPIN + 24;
const PROMO_END: u32 = PROMO_SWAP + 24;

pub(super) fn has_batchim(s: &str) -> bool {
    s.chars().rev().find(|c| !c.is_whitespace()).is_some_and(|c| {
        let n = c as u32;
        if (0xAC00..=0xD7A3).contains(&n) {
            (n - 0xAC00) % 28 != 0
        } else if c.is_ascii_digit() {
            // 원작 FUN_004105c9: 숫자 끝자리 (0 영, 1 일, 3 삼, 6 육, 7 칠, 8 팔 은 받침)
            matches!(c, '0' | '1' | '3' | '6' | '7' | '8')
        } else {
            false
        }
    })
}

#[derive(Clone, Copy, Debug)]
pub enum TurnStep {
    Poison(usize),
    Recover(usize),
}

#[derive(Clone, Debug)]
pub struct DmgWin {
    pub u: usize,
    pub hp: (i32, i32),
    pub mp: (i32, i32),
    pub ex: (i32, i32),
    pub wex: (i32, i32),
    pub aex: (i32, i32),
    pub t: u32,
    pub slow: bool,
    pub note: Option<String>,
    pub after_bean: Option<(usize, i32, i32)>,
}

impl DmgWin {
    pub fn new(u: usize, hp: (i32, i32), mp: (i32, i32), ex: (i32, i32)) -> Self {
        Self { u, hp, mp, ex, wex: (0, 0), aex: (0, 0), t: 0, slow: false, note: None, after_bean: None }
    }

    /// 지금 보이는 값 (원작: 2틱마다 1/5씩, 턴 시작 회복은 천천히 채움)
    fn at(&self, v: (i32, i32)) -> i32 {
        if self.slow {
            let k = self.t.min(18) as i32;
            v.0 + (v.1 - v.0) * k / 18
        } else {
            // 원작 FUN_00452964: 5번 × 1단위 (1.5틱) 에 걸쳐 줄어듦
            let k = (self.t * 2 / 3).min(5) as i32;
            v.0 + (v.1 - v.0) * k / 5
        }
    }
}

pub struct Battle {
    pub map_no: usize,
    pub map: Option<Pic>,
    pub cols: i32,
    pub rows: i32,
    pub terrain: Vec<u8>,
    pub cam: (i32, i32),
    pub units: Vec<Unit>,
    pub phase: Phase,
    pub turn: i32,
    pub turn_limit: i32,
    pub cursor: (i32, i32),
    /// 대사/해설 겹쳐 그리기용
    pub ui: story::Story,
    pub slots: Vec<(i32, i32)>,
    /// 절 0 이동(op32 방식 1) 반영 후 실제 시작 칸 좌표
    pub slot_pos: Vec<(i32, i32)>,
    /// 출진 칸이 실제 대본에서 지정되었는가 ((0, 0) 모서리 배치 S_13 10번 칸과 빈 뒤쪽 칸 구분)
    pub slot_used: Vec<bool>,
    /// 출진 칸이 '나중에 등장' 인가 (원작 op4b 마지막 인자 1 → op4c 방식 1 출진 번호로 불러냄)
    pub slot_hidden: Vec<bool>,
    /// 절 0 등장(op4c 방식 1) 이후에도 여전히 숨겨져 있는 원군·복병 칸인가
    pub slot_cur_hidden: Vec<bool>,
    /// 출진 칸 방향 (원작 op4b 인자 3, 우리 방향 값으로)
    pub slot_dir: Vec<u8>,
    /// 절 0 에서 인물 번호로 직접 이동시킨 조조군 장수 (고정 배치 판정 보조)
    pub s0_scripted_pids: Vec<usize>,
    /// 전투 시작 전 배치 슬롯 목록 (비어 있지 않으면 배치 단계 진행 중)
    pub deploy_slots: Vec<DeploySlot>,
    pub deploy_sel: Option<usize>,
    pub deploy_focus_idx: usize,
    pub deploy_hover_btn: Option<u8>,
    hover_cell: Option<(i32, i32)>,
    /// 배치 완료 직후 재생할 "작전개시" 연출 대기 여부
    pub pending_intro: bool,
    pub targets: Vec<usize>,
    /// 승리 목표 장수 (원작 op45 인자 5 → +0x3d04/06: 이 장수가 퇴각하면 승리) · 패배 목표 장수 (인자 7 → +0x3d08/0a: 대개 조조)
    pub win_target: Option<usize>,
    pub lose_target: Option<usize>,
    /// 전투 전체 레벨 보정 (원작 op45 인자 3 → DAT_004a159b: 50 이하 +값, 그 위 −(값−50))
    pub level_bias: i32,
    pub message: Option<(String, u32)>,
    pub popup: Option<(i32, i32, String, u32)>,
    pub objective: String,
    pub started: bool,
    drag: Option<(i32, i32, i32, i32, bool)>,
    pub jobs: Rc<Vec<u8>>,
    pub terrain_tab: Rc<Vec<u8>>,
    /// 아이템 표 (DATA.E5[1])
    pub items: Rc<Vec<u8>>,
    /// 진행 중인 물리 공격 타격 대기열 (원작 FUN_00406851: 일제 타격 단위)
    pub strikes: VecDeque<Strike>,
    /// 책략 표
    pub strategies: Rc<Vec<Strategy>>,
    /// 소지품 (아이템, 레벨) — 전투 끝나면 엔진에 되돌림
    pub inventory: Vec<(u8, u8)>,
    pub rng: u32,
    pub attack_target: Option<(usize, u32)>,
    /// 표시 색 (이동 범위, 공격 범위, 아군 막대, 적 막대, 흰색, 노랑, 검정)
    pub col: [u8; 7],
    /// 시험용: 아군 강화
    pub cheat: bool,
    strike_t: u32,
    killed_by: Option<usize>,
    /// 방천화극 이어 치기를 이번 공격에 했나 (원작 FUN_0043fbea: 한 번만)
    chained: bool,
    /// 콩주머니 자동 사용 연출 대기열·진행 상태 (부대, 회복 전 HP, 회복 후 HP) 및 지연된 공격자 경험치 정산
    bean_queue: VecDeque<(usize, i32, i32)>,
    bean_anim: Option<(usize, i32, i32, u32)>,
    pending_flush: Option<usize>,
    cast_fx: Vec<(i32, i32)>,
    /// 맵 물체 (op58): (x, y, 종류, 원래 지형). 종류 0 불, 1 짚더미, 2 타는 짚더미, 4.. 성문 등 (GATE.E5)
    pub objs: Vec<(i32, i32, u8, u8)>,
    /// 칸별 겹침 그림 종류 (0xFF 없음, 원작 지도 +8000)
    pub overlay: Vec<u8>,
    /// 겹침 그림 (MARK.E5: 불 4장, 짚더미 2장, 타는 짚더미 2장)
    pub mark_tiles: Vec<Pic>,
    /// 덮어 그릴 GATE.E5 그림 (번호, x, y) — 엔진이 읽어 붙임
    pub gate_queue: Vec<(usize, i32, i32)>,
    /// 목표 구역 표시 (op5b: x1, y1, x2, y2)
    pub goal_zone: Option<(i32, i32, i32, i32)>,
    /// op47 적 목록 순서 (op55 번호 지정용)
    pub list47: Vec<usize>,
    /// 출진 순서 (원작 DAT_0049d708 목록 = 출진 칸 순서). 스크립트의 '방식 1 = 출진 번호' 가 가리킴
    pub sortie: Vec<usize>,
    /// 일기토 화면
    pub duel: Option<super::duel::Duel>,
    /// 전투 시작 연출 진행 틱 (원작 op5a FUN_0044db19: 가장자리부터 열고 "작전개시")
    pub intro: Option<u32>,
    pub intro_mask: Option<super::duel::Mask>,
    /// 전투 이름 글자 (있으면 맵 대신 검은 화면에 이름만)
    pub title_mask: Option<super::duel::Mask>,
    /// 차례 알림 큰 글자 (진영, 턴)
    pub banner: Option<(super::duel::Mask, Option<super::duel::Mask>)>,
    /// 책략 연출 (원작 MEFF/MCALL)
    pub fx: Option<super::fx::Fx>,
    /// 책략 연출 다음 단계들 (MCALL 뒤 대상마다 MEFF — 원작 FUN_00423b57)
    cast_stages: VecDeque<(u8, Vec<(i32, i32)>)>,
    /// 책략 효과 뒤에 이어 볼 연출 (팔진도 결과별·청룡 타격·대상별 결과 — 원작 FUN_0042437d / FUN_00424b40)
    post_fx: Vec<(u8, Vec<(i32, i32)>)>,
    /// 날씨 (원작 0x4be480: +0x11 기후, +4 칸 — op45 인자 8·9). 차례마다 칸이 무작위로 옮겨 감 (FUN_0044c102)
    pub weather_kind: u8,
    pub weather_pos: u8,
    /// 날씨 그림 (날씨, WEATHER.E5 항목 = 216×50 × 4장)
    pub weather_pic: Option<(u8, Rc<Vec<u8>>)>,
    /// 연출 읽기 요청 (연출 번호, 중심들) — 엔진이 읽어 fx 로
    pub fx_req: Option<(u8, Vec<(i32, i32)>)>,
    cast_applied: bool,
    cast_end: Option<u32>,
    /// 낼 효과음 (엔진이 가져감)
    pub sounds: Vec<String>,
    pub icons: Rc<super::icons::Icons>,
    /// 전체 지도 (원작 SMLMAP.E5, 칸당 6픽셀) 와 표시 여부
    pub minimap: Option<Rc<Pic>>,
    /// MARK.E5 원본 (지형 가림 마스크·게이지 무늬·아이콘)
    pub mark: Rc<Vec<u8>>,
    /// 인물 이름 (정보창)
    pub names: Rc<Vec<String>>,
    pub show_minimap: bool,
    /// 눌러 본 부대 정보창 (부대, 남은 틱)
    info_unit: Option<(usize, u32)>,
    /// 피해·회복 창 (원작 FUN_00452964 / FUN_00452016)
    pub dmg_win: Option<DmgWin>,
    /// 레벨업 대기 (부대, 새 레벨) 와 지금 보이는 레벨업 (원작 FUN_00407758: 돌기 동작 11, SE11, 알림 창)
    pub levelups: VecDeque<(usize, i32)>,
    pub lvup: Option<LvUp>,
    /// 장비 레벨업 줄과 진행 중인 연출
    pub gearups: VecDeque<GearUp>,
    pub gear_anim: Option<GearUp>,
    /// 연출용 틱
    pub anim_tick: u32,
    /// 다음에 보여줄 창들 (책략이 여럿을 맞힐 때)
    dmg_queue: VecDeque<DmgWin>,
    /// 책략 연출 중 대상 칸에 남는 숫자 (부대, 양, MP면 true) — 원작 FUN_0042459c → FUN_00451ad1
    cast_nums: Vec<(usize, i32, bool)>,
    /// 차례로 재생할 상태 변화 연출 (MEFF 번호, 중심) — 원작 FUN_0045ca55 → FUN_0044080f
    pub fx_queue: VecDeque<(u8, Vec<(i32, i32)>, Option<FxEffect>)>,
    /// 턴 시작 때 한 장수씩 화면을 맞춰 보여 줄 독·지형·아이템 회복 및 경험치 순서 (원작 FUN_0044ffb8 / FUN_0043eeed)
    pub turn_steps: VecDeque<TurnStep>,
    pub turn_hold: u32,
    /// 지금 재생 중인 연출이 끝나면 적용할 변화
    pub fx_after: Option<FxEffect>,
    /// 중간 저장에서 되살릴 지형·겹침
    pub restore_terrain: Option<(Vec<u8>, Vec<u8>)>,
    /// 승리 조건 글 (op19)
    pub victory_text: String,
    /// 지형 이름 (TERRAIN.TXT, 원작 0x494120)
    pub terrain_names: Rc<Vec<String>>,
    /// 메뉴 열기 요청 (웹 버튼)
    pub open_menu: bool,
    /// 메뉴에서 "전투 보상" 을 고름 → 엔진이 창을 열어 줌
    pub want_rewards: bool,
    /// 마지막 화면 팔레트 (아이콘 색 맞춤용)
    pub pal_cache: crate::palette::Palette,
    /// 직업 이름 (JOBS.TXT)
    pub job_names: Rc<Vec<String>>,
    /// 이번 공격 전 공격자 경험치 (부대, 경험치, 레벨)
    atk_exp: Option<(usize, u8, u8)>,
    /// 타격마다 계산한 경험치·무기 경험치 중 가장 큰 값 (부대, 값) — 그 부대의 타격이 끝나면 한 번에 (원작 FUN_00406163 → FUN_00405fcc)
    strike_exp: Vec<(usize, u32)>,
    strike_wexp: Vec<(usize, u32)>,
    ai_plan: Option<AiPlan>,
    /// 이번 차례 AI 행동 순서 (원작 FUN_0044fad1)
    ai_order: Vec<usize>,
    ai_order_side: Option<Side>,
    /// 차례 도중 등장·증원·AI 변경·회귀가 있으면 행동 순서를 다시 매김 (원작 +0x504 / DAT_004be984)
    pub ai_dirty: bool,
    cast_t: u32,
    /// 시험 기록용
    pub cast_log: Vec<String>,
    /// 퇴각 대사를 이미 한 장수 (원작 FUN_004438a5 → FUN_00443ad0)
    pub retire_said: Vec<usize>,
    /// 퇴각 대사를 하지 않을 장수 (원작 op1b → 부대 +0x20 = 0)
    pub no_retire_line: Vec<usize>,
    /// 턴 제한 초과 알림을 했나 (원작 FUN_00450f0b: "전투를 오래 끌었으므로 퇴각하겠습니다." → 조조군 퇴각)
    pub limit_said: bool,
    /// 맞는 쪽들이 원래 보던 방향 (타격 동안 공격자를 봄, 원작 FUN_00405aa4 가 되돌림)
    def_dirs: Vec<(usize, u8)>,
    /// 회심 기 모으기 진행 (원작 FUN_00404849 단위 8: SE33 + 6단위 동안 점점 밝게), 이번 타격에 했나, 활 부대 8단위 멈춤 진행
    pub charge: Option<u32>,
    charged: bool,
    bow_hold: u32,
    /// 회심 공격 외침을 할 장수 (원작 FUN_005aa4: 회심이면 25 %) / 이번 타격은 이미 정함
    pub shout: Option<usize>,
    /// 도구 쓰기 연출의 아이템 그림 (32×32, 엔진이 넣어 줌)
    pub tool_pic: Option<Rc<Pic>>,
    /// 책략 대상 고르기에서 효과 범위를 보여 줄 칸
    pub strat_aim: Option<(i32, i32)>,
    /// 책략·도구 목록 스크롤 상태 (맨 윗줄, 선택 줄, 드래그 중: 시작 y·시작 top·이동 여부·누른 줄)
    list_top: usize,
    list_sel: usize,
    list_drag: Option<(i32, usize, bool, usize)>,
    /// 장수 정보 창 열기 요청 (부대) — 길게 누르기·오른쪽 클릭 (원작 FUN_0047b36a)
    pub open_info: Option<usize>,
    /// 부대를 눌러 본 적이 있나 (처음 안내용)
    pub unit_tapped: bool,
    /// 정보 창을 연 누름이 끝날 때까지 탭 무시
    suppress_tap: bool,
    /// 아이템 얻기 연출 (부대, 아이템, 틱) — 원작 FUN_0045b8fb: 부대 칸 위로 32×32 그림이 8단위 동안 떠오름
    pub item_rise: Option<(usize, u8, u32)>,
    pub item_pic: Option<Rc<Pic>>,
    /// 사건 조건에 맞은 부대 (원작 0x4c0568 +0 → op3d 0x401), 마지막으로 행동한 부대 (+4 → 0x403, 쓰러뜨린 쪽)
    pub event_unit: Option<usize>,
    pub last_actor: Option<usize>,
    /// 맞은 부대들 위 데미지 숫자 (원작 FUN_00451ad1: 부대, 값, MP 면 true)
    pub dmg_nums: Vec<(usize, i32, bool)>,
    shout_checked: bool,
}

/// 물리 타격의 개별 피격 대상 결과 (원작 FUN_00406163 / FUN_00405be9)
#[derive(Clone, Debug)]
pub struct StrikeHit {
    pub target: usize,
    pub dmg: Option<i32>,
    pub mp_dmg: bool,
    pub set_status: u8,
}

/// 물리 공격 한 번 휘두르기 단위 (주 대상 + 광역 무기·병과 주변 대상들)
#[derive(Clone, Debug)]
pub struct Strike {
    pub attacker: usize,
    pub targets: Vec<StrikeHit>,
    pub crit: bool,
}

/// 컴퓨터 행동 계획
#[derive(Clone, Debug)]
pub enum AiPlan {
    Attack(usize),
    Strat(u8, (i32, i32)),
}

/// 직업 → 그림 그룹 (원작 FUN_00406ce7 표)
const JOB_GROUP: [u8; 53] = [
    5, 5, 5, 0, 1, 2, 6, 7, 8, 3, 4, 5, 9, 10, 11, 0x12, 0x13, 0x14, 0xC, 0xD, 0xE, 0xF, 0x10, 0x11, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x17, 0x17,
    0x17, 0xE, 0xE, 0xE, 0x21, 0x22, 0x20, 0x1F, 0x1E, 0x17, 0x17, 0x27, 0x23, 0x24, 0x25, 0x26, 0x44, 0x45,
];

/// 고유 그림이 있는 인물 (원작 FUN_00406e15)
fn unique_group(person: usize, job: u8) -> Option<u8> {
    let k = job % 3;
    Some(match person {
        0 => b'(' + k,
        1 => b'+' + k,
        2 => b'.' + k,
        3 => if k != 0 { 0x4D } else { 0x39 },
        0xF => b'I' + k,
        0x10 => b'F' + k,
        0x11 => b'1' + k,
        0x13 => b'4' + k,
        0x20 => if k != 0 { 0x37 } else { 0x4C },
        0x21 => if k != 0 { 0x4E } else { 0x3A },
        0x22 => b';',
        0x23 | 0xAA..=0xAD => b'8',
        0x48 => b'O',
        0x4C | 99 | 100 => b'<',
        0x4D => b'?',
        0x51 => b'A',
        0x65 => b'C',
        0x77 => b'B',
        0x95 => b'D',
        0xA2 | 0xA9 => b'R',
        0xA3 => b'P',
        0xA4 => b'Q',
        0xA5 => b'@',
        0xA6..=0xA8 => b'=',
        _ => return None,
    })
}

/// 원작 방향 값 (0 위·1 오른쪽·2 아래·3 왼쪽, FUN_0043737a) → 우리 값 (0 아래·1 위·2 왼쪽·3 오른쪽). 그 밖 = 없음
pub fn orig_dir(v: i32) -> Option<u8> {
    match v {
        0 => Some(1),
        1 => Some(3),
        2 => Some(0),
        3 => Some(2),
        _ => None,
    }
}

pub fn sprite_index(person: usize, job: u8, side: Side) -> usize {
    let g = unique_group(person, job).unwrap_or_else(|| JOB_GROUP.get(job as usize).copied().unwrap_or(0));
    if g < 0x22 {
        g as usize * 3 + side.color()
    } else {
        g as usize + 0x44
    }
}

/// 48×48 칸들을 이어 붙인 맵 → 한 장
pub fn untile_map(d: &[u8], cols: usize, rows: usize) -> Pic {
    let w = cols * 48;
    let mut px = vec![0u8; w * rows * 48];
    for t in 0..cols * rows {
        let (tx, ty) = (t % cols, t / cols);
        for y in 0..48 {
            let s = t * 2304 + y * 48;
            let o = (ty * 48 + y) * w + tx * 48;
            if let Some(src) = d.get(s..s + 48) {
                px[o..o + 48].copy_from_slice(src);
            }
        }
    }
    Pic::new(w, rows * 48, px)
}

impl Battle {
    pub fn new(map_no: usize, jobs: Rc<Vec<u8>>, terrain_tab: Rc<Vec<u8>>) -> Self {
        Self {
            map_no,
            map: None,
            cols: 20,
            rows: 20,
            terrain: Vec::new(),
            cam: (0, 0),
            units: Vec::new(),
            phase: Phase::Script,
            turn: 1,
            turn_limit: 99,
            cursor: (0, 0),
            ui: story::Story::default(),
            slots: vec![(0, 0); 16],
            slot_pos: vec![(0, 0); 16],
            slot_used: vec![false; 16],
            slot_hidden: vec![false; 16],
            slot_cur_hidden: vec![false; 16],
            slot_dir: vec![0; 16],
            s0_scripted_pids: Vec::new(),
            deploy_slots: Vec::new(),
            deploy_sel: None,
            deploy_focus_idx: 0,
            deploy_hover_btn: None,
            hover_cell: None,
            pending_intro: false,
            targets: Vec::new(),
            win_target: None,
            level_bias: 0,
            lose_target: None,
            message: None,
            popup: None,
            objective: String::new(),
            started: false,
            drag: None,
            jobs,
            terrain_tab,
            items: Rc::new(Vec::new()),
            strikes: VecDeque::new(),
            strategies: Rc::new(Vec::new()),
            inventory: Vec::new(),
            rng: 12345,
            attack_target: None,
            col: [85, 58, 85, 58, 18, 251, 31],
            cheat: false,
            strike_t: 0,
            killed_by: None,
            chained: false,
            bean_queue: VecDeque::new(),
            bean_anim: None,
            pending_flush: None,
            cast_fx: Vec::new(),
            objs: Vec::new(),
            overlay: Vec::new(),
            mark_tiles: Vec::new(),
            gate_queue: Vec::new(),
            goal_zone: None,
            list47: Vec::new(),
            sortie: Vec::new(),
            duel: None,
            intro: None,
            intro_mask: None,
            title_mask: None,
            banner: None,
            fx: None,
            fx_req: None,
            cast_stages: VecDeque::new(),
            post_fx: Vec::new(),
            weather_kind: 0,
            weather_pos: 1,
            weather_pic: None,
            cast_applied: false,
            cast_end: None,
            sounds: Vec::new(),
            icons: Rc::new(Default::default()),
            minimap: None,
            mark: Rc::new(Vec::new()),
            names: Rc::new(Vec::new()),
            show_minimap: false,
            info_unit: None,
            dmg_win: None,
            levelups: VecDeque::new(),
            lvup: None,
            gearups: VecDeque::new(),
            gear_anim: None,
            anim_tick: 0,
            dmg_queue: VecDeque::new(),
            cast_nums: Vec::new(),
            fx_queue: VecDeque::new(),
            turn_steps: VecDeque::new(),
            turn_hold: 0,
            fx_after: None,
            restore_terrain: None,
            victory_text: String::new(),
            terrain_names: Rc::new(Vec::new()),
            open_menu: false,
            want_rewards: false,
            pal_cache: [[0; 3]; 256],
            job_names: Rc::new(Vec::new()),
            atk_exp: None,
            strike_exp: Vec::new(),
            strike_wexp: Vec::new(),
            ai_order: Vec::new(),
            ai_order_side: None,
            ai_dirty: false,
            ai_plan: None,
            cast_t: 0,
            cast_log: Vec::new(),
            retire_said: Vec::new(),
            no_retire_line: Vec::new(),
            limit_said: false,
            def_dirs: Vec::new(),
            charge: None,
            charged: false,
            bow_hold: 0,
            shout: None,
            tool_pic: None,
            open_info: None,
            strat_aim: None,
            list_top: 0,
            list_sel: 0,
            list_drag: None,
            unit_tapped: false,
            suppress_tap: false,
            item_rise: None,
            item_pic: None,
            event_unit: None,
            last_actor: None,
            dmg_nums: Vec::new(),
            shout_checked: false,
        }
    }

    pub fn rand3(&mut self) -> usize {
        self.rand(3) as usize
    }

    fn rand(&mut self, n: i32) -> i32 {
        self.rng = self.rng.wrapping_mul(1103515245).wrapping_add(12345);
        ((self.rng >> 16) as i32 & 0x7FFF) % n.max(1)
    }

    pub fn set_map(&mut self, img: &[u8], hex: &[u8]) {
        self.cols = hex[0] as i32 * 16 / CELL;
        self.rows = hex[1] as i32 * 16 / CELL;
        self.terrain = hex[2..].to_vec();
        self.overlay = vec![0xFF; (self.cols * self.rows) as usize];
        self.map = Some(untile_map(img, self.cols as usize, self.rows as usize));
    }

    /// 물체 놓기 (원작 FUN_00458120): 지형을 바꾸고 원래 지형을 기억. 종류 0 → 지형 0x1A, 1·2 → 0x1B.
    /// 반환: 바로 옆에 이미 성문이 있는지 (두 칸짜리 성문의 둘째 칸)
    pub fn place_obj(&mut self, kind: u8, terr: u8, x: i32, y: i32) -> bool {
        if x < 0 || y < 0 || x >= self.cols || y >= self.rows || self.objs.iter().any(|o| (o.0, o.1, o.2) == (x, y, kind)) {
            return false;
        }
        let terr = match kind {
            0 => 0x1A,
            1 | 2 => 0x1B,
            _ => terr,
        };
        let i = (y * self.cols + x) as usize;
        let old = self.terrain.get(i).copied().unwrap_or(0);
        self.objs.push((x, y, kind, old));
        let near = terr == 0x11 && [(-1, 0), (1, 0), (0, -1), (0, 1)].iter().any(|&(dx, dy)| self.terr_at(x + dx, y + dy) == Some(0x11));
        if let Some(t) = self.terrain.get_mut(i) {
            *t = terr;
        }
        if kind < 4 {
            self.overlay[i] = kind;
        } else {
            self.gate_queue.push((kind as usize * 2 - 8, x, y));
        }
        near
    }

    /// 물체 치우기 (원작 FUN_004587a1): 원래 지형으로. 반환: 치운 것이 성문이었나
    pub fn remove_obj(&mut self, kind: u8, x: i32, y: i32) -> bool {
        let Some(k) = self.objs.iter().position(|o| (o.0, o.1, o.2) == (x, y, kind)) else { return false };
        let (_, _, _, old) = self.objs.remove(k);
        let i = (y * self.cols + x) as usize;
        let was_gate = self.terrain.get(i) == Some(&0x11);
        if let Some(t) = self.terrain.get_mut(i) {
            *t = old;
        }
        if kind < 4 {
            self.overlay[i] = 0xFF;
        } else {
            self.gate_queue.push((kind as usize * 2 - 7, x, y));
        }
        was_gate
    }

    fn terr_at(&self, x: i32, y: i32) -> Option<u8> {
        if x < 0 || y < 0 || x >= self.cols || y >= self.rows {
            return None;
        }
        self.terrain.get((y * self.cols + x) as usize).copied()
    }

    /// GATE.E5 그림 (3×3 칸, 칸마다 48×48) 을 (x, y) 둘레에 덮어 그림
    pub fn patch_gate(&mut self, d: &[u8], x: i32, y: i32) {
        let (cols, rows) = (self.cols, self.rows);
        let Some(m) = self.map.as_mut() else { return };
        let mut k = 0;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (tx, ty) = (x + dx, y + dy);
                if tx >= 0 && ty >= 0 && tx < cols && ty < rows {
                    for yy in 0..48 {
                        let s = k * 2304 + yy * 48;
                        let o = (ty as usize * 48 + yy) * m.w + tx as usize * 48;
                        if let Some(src) = d.get(s..s + 48) {
                            m.px[o..o + 48].copy_from_slice(src);
                        }
                    }
                }
                k += 1;
            }
        }
    }

    fn job_byte(&self, job: u8, i: usize) -> u8 {
        self.jobs.get(job as usize * 27 + i).copied().unwrap_or(0)
    }

    pub fn make_unit(&self, off: Officer, side: Side, x: i32, y: i32) -> Unit {
        let person = off.person;
        Unit {
            person,
            side,
            x,
            y,
            px: (x * CELL) as f32,
            py: (y * CELL) as f32,
            path: VecDeque::new(),
            dir: 0,
            hp: off.hp_max(&self.items) as i32,
            max_hp: off.hp_max(&self.items) as i32,
            level: off.level as i32,
            job: off.job,
            mp: off.mp_max(&self.items) as i32,
            state: [3; 5],
            mv_state: 3,
            status: 0,
            acted: false,
            visible: true,
            gone: false,
            ai: 0,
            ai_target: None,
            ai_person: None,
            sprite: None,
            atk: None,
            spc: None,
            sprite_idx: sprite_index(person, off.job, side),
            pose: None,
            fade: 16,
            leave: None,
            appear: None,
            third: false,
            end_dir: None,
            motion: None,
            off,
        }
    }

    /// (x, y) 에서 가장 가까운 빈 칸 (지나갈 수 있는 곳)
    /// 부대를 놓을 빈 칸 (원작 FUN_004411b0): 그 칸이 비고 그 병종이 설 수 있으면 그대로.
    /// 아니면 위·오른쪽·아래·왼쪽 순으로 한 칸씩 옮겨 가며 (4번) 그 칸과 둘레 4칸을 보고, 그래도 없으면
    /// 지도 전체에서 가장 가까운 (맨해튼 거리, 위 줄·왼쪽 먼저) 빈 칸. 다른 부대가 걸어가는 도착 칸도 찬 것으로 봄
    pub fn free_cell(&self, u: usize, x: i32, y: i32) -> (i32, i32) {
        const D: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];
        let inb = |cx: i32, cy: i32| cx >= 0 && cy >= 0 && cx < self.cols && cy < self.rows;
        let taken = |cx: i32, cy: i32| {
            self.units.iter().enumerate().any(|(i, o)| i != u && o.visible && ((o.x, o.y) == (cx, cy) || o.path.back() == Some(&(cx, cy))))
        };
        let ok = |cx: i32, cy: i32| inb(cx, cy) && !taken(cx, cy) && self.move_cost_of(u, cx, cy).is_some();
        let mut c = inb(x, y).then_some((x, y));
        for d in D {
            if let Some((cx, cy)) = c {
                if ok(cx, cy) {
                    return (cx, cy);
                }
                for e in D {
                    if ok(cx + e.0, cy + e.1) {
                        return (cx + e.0, cy + e.1);
                    }
                }
            }
            c = c.map(|(cx, cy)| (cx + d.0, cy + d.1)).filter(|&(cx, cy)| inb(cx, cy));
        }
        let mut best = None;
        for cy in 0..self.rows {
            for cx in 0..self.cols {
                if ok(cx, cy) {
                    let dist = (cx - x).abs() + (cy - y).abs();
                    if best.is_none_or(|(bd, _)| dist < bd) {
                        best = Some((dist, (cx, cy)));
                    }
                }
            }
        }
        best.map_or((x, y), |b| b.1)
    }

    /// 부대를 (x, y) 근처 빈 칸에 바로 놓음 (등장·출진 배치·증원)
    /// 숨어 있던 부대가 나타나는 연출 (원작 FUN_004590ce / FUN_0045b181): 그 칸이 보이게 화면 이동, 보통은 SE15,
    /// 특수 부대 (인물 0xA2..0xA9 이거나 병과 0x31·0x32, FUN_004593a1) 는 SE42 와 함께 솟아오름 (12단위). 그 뒤 4단위 대기. 반환: 대기 틱
    pub fn appear_fx(&mut self, u: usize) -> u32 {
        let (x, y) = (self.units[u].x, self.units[u].y);
        if x * CELL < self.cam.0 || x * CELL + CELL > self.cam.0 + 640 || y * CELL < self.cam.1 + TOP_BAR || y * CELL + CELL > self.cam.1 + 480 {
            self.focus(x, y);
        }
        let un = &self.units[u];
        let special = (0xA2..=0xA9).contains(&un.person) || matches!(un.job, 0x31 | 0x32);
        if special {
            self.sounds.push("SE42.WAV".into());
            self.units[u].appear = Some(0);
            (12 + 4) * 3 / 2
        } else {
            self.sounds.push("SE15.WAV".into());
            4 * 3 / 2
        }
    }

    pub fn place_at(&mut self, u: usize, x: i32, y: i32) -> (i32, i32) {
        let (x, y) = self.free_cell(u, x, y);
        let un = &mut self.units[u];
        un.x = x;
        un.y = y;
        un.px = (x * CELL) as f32;
        un.py = (y * CELL) as f32;
        un.path.clear();
        (x, y)
    }

    pub fn unit_of(&self, person: usize) -> Option<usize> {
        self.units.iter().position(|u| u.person == person)
    }

    pub fn at(&self, x: i32, y: i32) -> Option<usize> {
        self.units.iter().position(|u| u.visible && u.hp > 0 && u.x == x && u.y == y)
    }

    /// 책략 효과 범위 칸 (대상 고르기 때 커서에 표시): 청룡은 시전자 둘레, 모래폭풍·현무·백호는 맞는 부대들, 그 밖은 고른 칸 둘레
    pub fn strat_area_cells(&self, u: usize, sid: u8, c: (i32, i32)) -> Vec<(i32, i32)> {
        if self.strat(sid).is_none() {
            return Vec::new();
        }
        let inb = |p: &(i32, i32)| p.0 >= 0 && p.1 >= 0 && p.0 < self.cols && p.1 < self.rows;
        match sid {
            64 => {
                let (x, y) = (self.units[u].x, self.units[u].y);
                Self::range_offsets(0xC).into_iter().map(|(dx, dy)| (x + dx, y + dy)).filter(inb).collect()
            }
            14 | 66 | 67 => self.strat_victims(u, sid, c).into_iter().map(|t| (self.units[t].x, self.units[t].y)).collect(),
            _ => self.area_at(u, sid, c).into_iter().filter(inb).collect(),
        }
    }

    /// 책략 효과 범위 칸 (원작 FUN_00437ea6): 0 한 칸, 1 십자, 2 3×3, 3 3×3+거리2 십자, 4 방향으로 한 칸 더, 5 방향으로 5칸 더 (폭염), 6 5×5 모서리 제외+거리3 십자
    fn area_at(&self, u: usize, sid: u8, c: (i32, i32)) -> Vec<(i32, i32)> {
        let Some(st) = self.strat(sid) else { return Vec::new() };
        let (ux, uy) = (self.units[u].x, self.units[u].y);
        let dir = ((c.0 - ux).signum(), (c.1 - uy).signum());
        if matches!(st.area, 4 | 5) && dir == (0, 0) {
            return vec![c];
        }
        Self::area_cells(st.area, c, dir)
    }

    /// 칸이 차 있나 (멈출 수 없음): 보이는 부대면 HP 0 이어도 — 쓰러졌지만 사건·퇴각 연출 전인 부대의 칸에
    /// 다른 부대가 들어가 겹쳐 서던 문제 (원작은 퇴각 처리 FUN_004438a5 가 끝나야 칸이 빔)
    pub fn occupied(&self, x: i32, y: i32) -> bool {
        self.units.iter().any(|u| u.visible && u.x == x && u.y == y)
    }

    fn terr(&self, x: i32, y: i32) -> u8 {
        self.terrain.get((y * self.cols + x) as usize).copied().unwrap_or(0)
    }

    /// 지형 표 행 (원작 FUN_00407bc0: 직업 < 39 → 직업/3, < 53 → 직업−26)
    fn move_row(job: u8) -> usize {
        if job < 0x27 { job as usize / 3 } else if job < 0x35 { job as usize - 0x1A } else { 0x1A }
    }

    fn move_cost(&self, job: u8, x: i32, y: i32) -> Option<i32> {
        let mt = Self::move_row(job);
        let t = self.terr(x, y) as usize;
        match self.terrain_tab.get(mt * 60 + 30 + t.min(29)) {
            Some(&0xFF) | None => None,
            Some(&c) => Some(c as i32),
        }
    }

    /// 지형 효과 (100 = 보통)
    fn terrain_bonus(&self, job: u8, x: i32, y: i32) -> i32 {
        let mt = Self::move_row(job);
        self.terrain_tab.get(mt * 60 + (self.terr(x, y) as usize).min(29)).map_or(100, |&v| v as i32 * 10)
    }

    /// 장비 특수 효과 값 (없으면 None)
    fn sp(&self, u: usize, code: u8) -> Option<u8> {
        self.units[u].off.special(&self.items, code)
    }

    /// (x, y) 가 u 에게 ZOC (상하좌우에 적) 인가 — 적토마('!')는 무시
    fn zoc(&self, u: usize, x: i32, y: i32) -> bool {
        if self.sp(u, 0x21).is_some() {
            return false;
        }
        let side = self.units[u].side;
        [(0, 1), (0, -1), (1, 0), (-1, 0)].iter().any(|&(dx, dy)| self.at(x + dx, y + dy).is_some_and(|o| self.units[o].side.hostile(side)))
    }

    /// 이동 비용 (적로 '"' 는 갈 수 있는 지형이면 모두 1, 원작 FUN_00441930)
    fn move_cost_of(&self, u: usize, x: i32, y: i32) -> Option<i32> {
        let c = self.move_cost(self.units[u].job, x, y)?;
        Some(if self.sp(u, 0x22).is_some() { 1 } else { c })
    }

    /// 부대 이동력 (원작 FUN_004418b0: 직업 + 이동 장비 보정, 이동 상태 <3 이면 −1, ≥4 이면 +2, 마비면 0)
    fn unit_mp(&self, ui: usize) -> i32 {
        let u = &self.units[ui];
        if u.status & status::PARALYZE != 0 {
            return 0;
        }
        let m = self.job_byte(u.job, 0) as i32 + u.off.equip_bonus(&self.items, 7) as i32;
        match u.mv_state {
            0..=2 => (m - 1).max(0),
            3 => m,
            _ => m + 2,
        }
    }

    /// 이동 비용 지도 (원작 FUN_0043a4a8 → 버퍼 +0x12c0): 출발 칸 0, 칸마다 지형 소모 이동력의 합이 가장 작은 값.
    /// block_foes = true 이면 적이 있는 칸은 못 지나고 적 옆 칸(ZOC)에서는 멈춤 (원작 FUN_00439ef9, 적토마 '!' 예외). 못 가는 칸 = i32::MAX
    fn cost_map_with(&self, ui: usize, mp: i32, block_foes: bool) -> Vec<i32> {
        let u = &self.units[ui];
        let mut best = vec![i32::MAX; (self.cols * self.rows).max(0) as usize];
        if u.x < 0 || u.y < 0 || u.x >= self.cols || u.y >= self.rows {
            return best;
        }
        let start = (u.x, u.y);
        let mut q = VecDeque::new();
        best[(u.y * self.cols + u.x) as usize] = 0;
        q.push_back((u.x, u.y));
        while let Some((x, y)) = q.pop_front() {
            let c = best[(y * self.cols + x) as usize];
            if block_foes && (x, y) != start && self.zoc(ui, x, y) {
                continue;
            }
            for (dx, dy) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= self.cols || ny >= self.rows {
                    continue;
                }
                let Some(cost) = self.move_cost_of(ui, nx, ny) else { continue };
                if block_foes {
                    if let Some(o) = self.at(nx, ny) {
                        if self.units[o].side.hostile(u.side) {
                            continue;
                        }
                    }
                }
                let nc = c + cost;
                if nc <= mp && nc < best[(ny * self.cols + nx) as usize] {
                    best[(ny * self.cols + nx) as usize] = nc;
                    q.push_back((nx, ny));
                }
            }
        }
        best
    }

    fn cost_map(&self, ui: usize, script: bool) -> Vec<i32> {
        if script {
            self.cost_map_with(ui, i32::MAX / 4, false)
        } else {
            self.cost_map_with(ui, self.unit_mp(ui), true)
        }
    }

    /// 이동 가능한 칸들 (적이 막음)
    pub fn reachable(&self, ui: usize) -> Vec<(i32, i32)> {
        let best = self.cost_map(ui, false);
        let u = &self.units[ui];
        let mut out = Vec::new();
        for y in 0..self.rows {
            for x in 0..self.cols {
                if best[(y * self.cols + x) as usize] != i32::MAX && (!self.occupied(x, y) || (x, y) == (u.x, u.y)) {
                    out.push((x, y));
                }
            }
        }
        out
    }

    /// 목표 칸까지 지형 이동 비용 거리 (부대 무시)
    fn dist_field(&self, job: u8, goal: (i32, i32)) -> Vec<i32> {
        let n = (self.cols * self.rows) as usize;
        let mut d = vec![i32::MAX / 2; n];
        let mut q = VecDeque::new();
        if goal.0 >= 0 && goal.1 >= 0 && goal.0 < self.cols && goal.1 < self.rows {
            d[(goal.1 * self.cols + goal.0) as usize] = 0;
            q.push_back(goal);
        }
        while let Some((x, y)) = q.pop_front() {
            let c = d[(y * self.cols + x) as usize];
            for (dx, dy) in [(0, 1), (0, -1), (1, 0), (-1, 0)] {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= self.cols || ny >= self.rows {
                    continue;
                }
                let Some(cost) = self.move_cost(job, nx, ny) else { continue };
                let i = (ny * self.cols + nx) as usize;
                if c + cost < d[i] {
                    d[i] = c + cost;
                    q.push_back((nx, ny));
                }
            }
        }
        d
    }

    /// 이동 경로 (원작 FUN_0043ce0c + FUN_00439fce): 도착 칸에서 거꾸로, 위·오른쪽·아래·왼쪽 중 비용 지도 값이 가장 작은 (같으면 앞 순서) 칸으로
    /// 한 칸씩 되짚어 출발 칸까지 → 뒤집음. 스크립트 이동(비트 0x80)도 먼저 적·ZOC 를 피해 가고, 막혔을 때만 적·ZOC 무시 지형 경로로 감.
    /// 길이 없으면 (스크립트 이동이 지형에 막힌 경우) 가로 먼저 그다음 세로로 한 칸씩 (대각선으로 미끄러지지 않게)
    fn route(&self, ui: usize, to: (i32, i32), script: bool) -> VecDeque<(i32, i32)> {
        let u = &self.units[ui];
        let start = (u.x, u.y);
        let mut path = VecDeque::new();
        if to == start {
            return path;
        }
        let idx = |x: i32, y: i32| (y * self.cols + x) as usize;
        let inb = |x: i32, y: i32| x >= 0 && y >= 0 && x < self.cols && y < self.rows;
        let (best, check_zoc) = if script {
            let b1 = self.cost_map_with(ui, 0xFE, true);
            if inb(to.0, to.1) && b1[idx(to.0, to.1)] != i32::MAX {
                (b1, true)
            } else {
                (self.cost_map_with(ui, i32::MAX / 4, false), false)
            }
        } else {
            (self.cost_map_with(ui, self.unit_mp(ui), true), true)
        };
        if inb(to.0, to.1) && best[idx(to.0, to.1)] != i32::MAX {
            let mut c = to;
            while c != start {
                path.push_front(c);
                let mut next: Option<((i32, i32), i32)> = None;
                for (dx, dy) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
                    let n = (c.0 + dx, c.1 + dy);
                    if !inb(n.0, n.1) {
                        continue;
                    }
                    if check_zoc && n != start && self.zoc(ui, n.0, n.1) {
                        continue;
                    }
                    let v = best[idx(n.0, n.1)];
                    if v < best[idx(c.0, c.1)] && next.is_none_or(|(_, bv)| v < bv) {
                        next = Some((n, v));
                    }
                }
                match next {
                    Some((n, _)) => c = n,
                    None => break,
                }
            }
            if c == start {
                return path;
            }
            path.clear();
        }
        if std::env::var("EKD5_ROUTE_LOG").is_ok() {
            eprintln!("경로 없음: 부대 {} {:?} → {:?} (스크립트 {script})", u.person, start, to);
        }
        let (mut x, mut y) = start;
        while x != to.0 {
            x += (to.0 - x).signum();
            path.push_back((x, y));
        }
        while y != to.1 {
            y += (to.1 - y).signum();
            path.push_back((x, y));
        }
        path
    }

    /// 공격 범위 (원작 FUN_00454878, 종류 = 직업표 +1): 0 상하좌우 1 주위 8칸 2 대각+2칸 십자 3 대각+거리2 테두리+3칸 십자
    /// 4 3에 거리3 테두리·(±2,±2) 5 상하좌우+2칸 십자 6 주위8+2칸 십자 7 맨해튼 4 8 맨해튼 4·5 9 2칸 십자 10 전체 11 없음
    pub fn range_offsets(kind: u8) -> Vec<(i32, i32)> {
        let ortho = [(0, -1), (0, 1), (-1, 0), (1, 0)];
        let diag = [(1, -1), (1, 1), (-1, 1), (-1, -1)];
        let cross2 = [(-2, 0), (2, 0), (0, -2), (0, 2)];
        let ring = |r: i32| -> Vec<(i32, i32)> {
            let mut v = Vec::new();
            for k in -1..=1 {
                v.push((k, -r));
                v.push((k, r));
                v.push((r, k));
                v.push((-r, k));
            }
            v
        };
        let manhattan = |d: i32| -> Vec<(i32, i32)> {
            let mut v = Vec::new();
            for y in -d..=d {
                for x in -d..=d {
                    if x.abs() + y.abs() == d {
                        v.push((x, y));
                    }
                }
            }
            v
        };
        let mut o: Vec<(i32, i32)> = Vec::new();
        match kind {
            0 => o.extend(ortho),
            1 => {
                o.extend(ortho);
                o.extend(diag);
            }
            2 => {
                o.extend(diag);
                o.extend(cross2);
            }
            3 | 0xC => {
                if kind == 0xC {
                    o.extend(ortho);
                }
                o.extend(diag);
                o.extend(ring(2));
                o.extend([(-3, 0), (3, 0), (0, -3), (0, 3)]);
            }
            4 | 0xD => {
                if kind == 0xD {
                    o.extend(ortho);
                }
                o.extend(diag);
                o.extend(ring(2));
                o.extend(ring(3));
                o.extend([(-2, -2), (2, 2), (2, -2), (-2, 2)]);
                o.extend([(-4, 0), (4, 0), (0, -4), (0, 4)]);
            }
            0xE => o.extend(ring(3)),
            0xF => {
                for k in -2..=2 {
                    o.extend([(k, -3), (k, 3), (3, k), (-3, k)]);
                }
            }
            5 => {
                o.extend(ortho);
                o.extend(cross2);
            }
            6 => {
                o.extend(ortho);
                o.extend(diag);
                o.extend(cross2);
            }
            7 => o.extend(manhattan(4)),
            8 => {
                o.extend(manhattan(4));
                o.extend(manhattan(5));
            }
            9 => o.extend(cross2),
            _ => {}
        }
        o.sort();
        o.dedup();
        o
    }

    fn range_kind(&self, ui: usize) -> u8 {
        // 몰우전('*') 은 공격 범위를 특수치로 (원작 FUN_00441a1f)
        self.sp(ui, 0x2A).unwrap_or_else(|| self.job_byte(self.units[ui].job, 1))
    }

    /// 물리 공격이 함께 맞히는 범위 종류 (원작 FUN_00407c08: 직업 0x10·0x11 → 1, 0x2B → 4, 사모 '+' → 특수치)
    fn splash_kind(&self, u: usize) -> u8 {
        match self.units[u].job {
            0x10 | 0x11 => 1,
            0x2B => 4,
            _ => self.sp(u, 0x2B).unwrap_or(0),
        }
    }

    /// 효과 범위 칸 (원작 FUN_00437ea6): 0 한 칸, 1 십자, 2 3×3, 3 3×3+거리2 십자, 4 방향으로 한 칸 더, 5 방향으로 5칸 더, 6 5×5 모서리 제외+거리3 십자
    pub fn area_cells(kind: u8, c: (i32, i32), dir: (i32, i32)) -> Vec<(i32, i32)> {
        let n4 = [(0, -1), (1, 0), (0, 1), (-1, 0)];
        let n8 = [(0, -1), (1, 0), (0, 1), (-1, 0), (1, -1), (1, 1), (-1, 1), (-1, -1)];
        let mut v = vec![c];
        match kind {
            1 => v.extend(n4.iter().map(|d| (c.0 + d.0, c.1 + d.1))),
            2 => v.extend(n8.iter().map(|d| (c.0 + d.0, c.1 + d.1))),
            3 => {
                v.extend(n8.iter().map(|d| (c.0 + d.0, c.1 + d.1)));
                v.extend([(2, 0), (-2, 0), (0, 2), (0, -2)].iter().map(|d| (c.0 + d.0, c.1 + d.1)));
            }
            4 => v.push((c.0 + dir.0, c.1 + dir.1)),
            5 => v.extend((1..=5).map(|k| (c.0 + dir.0 * k, c.1 + dir.1 * k))),
            6 => v.extend(Self::range_offsets(0xC).into_iter().map(|(dx, dy)| (c.0 + dx, c.1 + dy))),
            _ => {}
        }
        v
    }

    fn attack_cells(&self, ui: usize, from: (i32, i32)) -> Vec<(i32, i32)> {
        let k = self.range_kind(ui);
        if k == 10 {
            return (0..self.rows).flat_map(|y| (0..self.cols).map(move |x| (x, y))).collect();
        }
        Self::range_offsets(k)
            .into_iter()
            .map(|(dx, dy)| (from.0 + dx, from.1 + dy))
            .filter(|&(x, y)| x >= 0 && y >= 0 && x < self.cols && y < self.rows)
            .collect()
    }

    fn in_range(&self, ui: usize, from: (i32, i32), cell: (i32, i32)) -> bool {
        let k = self.range_kind(ui);
        k == 10 || Self::range_offsets(k).contains(&(cell.0 - from.0, cell.1 - from.1))
    }

    /// 사건 조건용 "u 가 v 를 칠 수 있는 자리" (원작 FUN_0045d2a1): 활·궁기병·포차 계열 (병종 2·4·5) 은 바로 옆 (범위 1) 만, 그 밖은 공격 범위
    pub fn event_reach(&self, u: usize, v: usize) -> bool {
        let k = if matches!(self.group(u), 2 | 4 | 5) { 1 } else { self.range_kind(u) };
        let (d0, d1) = (self.units[v].x - self.units[u].x, self.units[v].y - self.units[u].y);
        k == 10 || Self::range_offsets(k).contains(&(d0, d1))
    }

    fn targets_from(&self, ui: usize, from: (i32, i32)) -> Vec<usize> {
        let side = self.units[ui].side;
        self.attack_cells(ui, from).into_iter().filter_map(|(x, y)| self.at(x, y)).filter(|&t| self.units[t].side.hostile(side)).collect()
    }

    /// 능력치 (0 공격 1 방어 2 정신 3 순발 4 사기). 원작은 부대 상태(3 = 보통)에 따라 ×0.7 / ×1.2
    fn val(&self, u: usize, stat: u8) -> u32 {
        let v = self.units[u].off.value(&self.items, stat) as u32;
        match self.units[u].state[stat as usize] {
            0..=2 => v * 7 / 10,
            3 => v,
            _ => (v * 12 / 10).min(400),
        }
    }

    /// 쓸 수 있는 책략 (직업·레벨, MP, 봉책 아님)
    pub fn known_strategies(&self, u: usize) -> Vec<u8> {
        let un = &self.units[u];
        if un.status & status::SEAL != 0 {
            return Vec::new();
        }
        let mut v: Vec<u8> = self.strategies.iter().filter(|s| s.known(un.job, un.level as u8)).map(|s| s.id).collect();
        // 둔갑천서('3'): 상하좌우에 붙은 부대가 아는 책략도 씀 (원작 FUN_0043fef3 / FUN_00467a14)
        if self.sp(u, 0x33).is_some() {
            for (dx, dy) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
                if let Some(o) = self.at(un.x + dx, un.y + dy) {
                    let (j, l) = (self.units[o].job, self.units[o].level as u8);
                    for st in self.strategies.iter().filter(|s| s.known(j, l)) {
                        if !v.contains(&st.id) {
                            v.push(st.id);
                        }
                    }
                }
            }
        }
        // 보옥('2') 은 특수치 번호의 책략을 쓸 수 있게 함 (원작 FUN_00422439)
        if let Some(id) = self.sp(u, 0x32) {
            if !v.contains(&id) && self.strat(id).is_some() {
                v.push(id);
            }
        }
        v
    }

    /// 책략 MP (백우선 '1' 은 특수치로 나눔, 원작 FUN_004255a5)
    pub fn strat_mp(&self, u: usize, sid: u8) -> i32 {
        let m = self.strat(sid).map_or(0, |s| s.mp as i32);
        match self.sp(u, 0x31) {
            Some(v) if v > 0 => m / v as i32,
            _ => m,
        }
    }

    fn strat(&self, sid: u8) -> Option<&Strategy> {
        self.strategies.get(sid as usize)
    }

    /// 책략 사거리 칸
    pub fn strat_cells(&self, u: usize, sid: u8) -> Vec<(i32, i32)> {
        let Some(st) = self.strat(sid) else { return Vec::new() };
        let from = (self.units[u].x, self.units[u].y);
        let mut v: Vec<(i32, i32)> = if st.range == 10 {
            (0..self.rows).flat_map(|y| (0..self.cols).map(move |x| (x, y))).collect()
        } else {
            Self::range_offsets(st.range).into_iter().map(|(dx, dy)| (from.0 + dx, from.1 + dy)).collect()
        };
        if (st.target == 1 && sid != 57) || st.range == 11 {
            v.push(from);
        }
        v.retain(|&(x, y)| x >= 0 && y >= 0 && x < self.cols && y < self.rows);
        v.sort();
        v.dedup();
        v
    }

    /// 그 칸을 책략 주 대상으로 고를 수 있나 (원작 FUN_0045731d + FUN_00422aba):
    /// 사거리 11(자신·전체·날씨)은 자기 칸, 그 외는 대상 진영의 부대가 실제로 서 있는 칸이어야 함 (회귀는 자기 자신 제외)
    fn strat_can_aim(&self, u: usize, sid: u8, cell: (i32, i32)) -> bool {
        let Some(st) = self.strat(sid) else { return false };
        if st.range == 11 {
            return cell == (self.units[u].x, self.units[u].y) && (matches!(sid, 58..=60) || !self.strat_victims(u, sid, cell).is_empty());
        }
        let Some(t) = self.at(cell.0, cell.1) else { return false };
        let hostile = self.units[t].side.hostile(self.units[u].side);
        if (st.target == 0) != hostile {
            return false;
        }
        if sid == 57 && t == u {
            return false;
        }
        if !strategy::terrain_ok(sid, self.terr(cell.0, cell.1)) {
            return false;
        }
        !self.strat_victims(u, sid, cell).is_empty()
    }

    /// 그 칸에 책략을 쓰면 영향받는 부대들
    /// 책략 대상 (원작 FUN_004279e1 → FUN_004386ce: 범위 안 진영이 맞고 지형이 맞는 부대만 — FUN_00423012)
    fn strat_victims(&self, u: usize, sid: u8, cell: (i32, i32)) -> Vec<usize> {
        let Some(st) = self.strat(sid) else { return Vec::new() };
        let side = self.units[u].side;
        let live = |t: usize| self.units[t].visible && self.units[t].hp > 0;
        let terr_ok = |t: usize| strategy::terrain_ok(sid, self.terr(self.units[t].x, self.units[t].y));
        let n = self.units.len();
        match sid {
            // 모래폭풍 (FUN_004268d2): 맵의 모든 적
            14 => (0..n).filter(|&t| live(t) && self.units[t].side.hostile(side) && terr_ok(t)).collect(),
            // 청룡 (FUN_00427536): 고른 칸에 적이 있어야 하고, 대상은 시전자 둘레 (범위 6 = 8칸 + 2칸 고리 + 3칸 십자) 의 적
            64 => {
                if !self.at(cell.0, cell.1).is_some_and(|t| self.units[t].side.hostile(side)) {
                    return Vec::new();
                }
                let (x, y) = (self.units[u].x, self.units[u].y);
                Self::range_offsets(0xC).into_iter().filter_map(|(dx, dy)| self.at(x + dx, y + dy)).filter(|&t| self.units[t].side.hostile(side)).collect()
            }
            // 현무 (FUN_00426ea8): 맵의 모든 부대
            66 => (0..n).filter(|&t| live(t)).collect(),
            // 백호 (FUN_00426bab): 같은 편 모두
            67 => (0..n).filter(|&t| live(t) && !self.units[t].side.hostile(side)).collect(),
            _ => self
                .area_at(u, sid, cell)
                .into_iter()
                .filter_map(|(x, y)| self.at(x, y))
                .filter(|&t| if st.target == 0 { self.units[t].side.hostile(side) } else { !self.units[t].side.hostile(side) })
                .filter(|&t| terr_ok(t))
                .collect(),
        }
    }

    /// 지금 날씨 (0 맑음 1 흐림 2 비 3 호우 4 눈)
    pub fn weather(&self) -> u8 {
        WEATHER[(self.weather_kind as usize).min(4)][(self.weather_pos as usize).min(5)]
    }

    /// 날씨 칸 옮기기 (원작 FUN_0044c102): 6 미만이면 그 칸으로, 그 외는 무작위 —
    /// 0..7 난수가 칸+1 보다 작으면 한 칸 뒤, 크면 한 칸 앞 (둘레를 돎). 날씨가 바뀌면 날씨 띠 연출 (MEFF 52+날씨) 번호
    pub fn set_weather(&mut self, to: u8) -> Option<u8> {
        let before = self.weather();
        if to < 6 {
            self.weather_pos = to;
        } else {
            let r = self.rand(8);
            let mut p = self.weather_pos as i32 + 1;
            if r < p {
                p -= 1;
            } else if r > p {
                p += 1;
            }
            self.weather_pos = match p {
                0 => 5,
                7 => 0,
                _ => (p - 1) as u8,
            };
        }
        let now = self.weather();
        (now != before).then_some(52 + now)
    }

    /// 날씨가 바뀌는 연출 자리 = 위 띠의 날씨 그림 가운데 (216×50 연출이 잠깐 맵에 걸침)
    pub fn weather_fx_at(&self) -> (i32, i32) {
        (self.cam.0 + WEATHER_WIN.0 + WEATHER_WIN.2 / 2, self.cam.1 + 25)
    }

    /// 지금 쓸 수 있나 (원작 FUN_00422439): 불 계통은 비·호우·눈이면 못 씀, 명상은 HP 3 이상, 청룡은 비 이상, 주작은 맑음, 현무는 흐림
    pub fn strat_usable(&self, u: usize, sid: u8) -> bool {
        self.strat_block(u, sid).is_none()
    }

    /// 책략을 지금 못 쓰는 까닭 (원작 FUN_00422439 의 알림 그대로). 불 계통은 비·호우·눈이면 안 됨, 0x3e 는 HP 3 이상,
    /// 사신 책략 (64..67) 은 그 번호의 보옥 ('2') 을 장비해야 하고 (배운 병과도), 청룡 악천후·주작 맑음·현무 흐림일 때만
    pub fn strat_block(&self, u: usize, sid: u8) -> Option<String> {
        let w = self.weather();
        if (64..=67).contains(&sid) && self.sp(u, 0x32) != Some(sid) {
            let st = self.strat(sid).map_or(String::new(), |s| s.name.clone());
            let gem = (0..0x68u8)
                .find(|&i| self.items.get(i as usize * 25 + 17) == Some(&0x32) && self.items.get(i as usize * 25 + 21) == Some(&sid))
                .map_or(String::new(), |i| crate::officer::item_name(&self.items, i));
            return Some(format!("{st}{} 발동하려면 {gem}{} 필요합니다.", if has_batchim(&st) { "을" } else { "를" }, if has_batchim(&gem) { "이" } else { "가" }));
        }
        match sid {
            0..=4 if w > 1 => Some("악천후 때는 사용할 수 없습니다.".into()),
            62 if self.units[u].hp < 3 => Some("HP가 모자랍니다.".into()),
            64 if w < 2 => Some("악천후 때 이외는 사용할 수 없습니다.".into()),
            65 if w != 0 => Some("맑은 날씨 이외는 사용할 수 없습니다.".into()),
            66 if w != 1 => Some("흐린 날씨 이외는 사용할 수 없습니다.".into()),
            _ => None,
        }
    }

    /// 책사 계열 (원작 FUN_0044214e: 병과 8~11, 0x12~0x14) — 공격 올림·내림이 정신에 걸림
    fn mental_class(&self, u: usize) -> bool {
        let j = self.units[u].job;
        let c = if j < 0x27 { j / 3 } else if j < 0x35 { j - 0x1A } else { 0x1B };
        matches!(c, 8..=11 | 0x12..=0x14)
    }

    /// 능력 상태 바꾸기 (원작 FUN_0042334a → FUN_00441aef): 보통(3)에서 올리면 6, 내리면 0, 반대쪽이면 보통으로.
    /// k: 0 공격(책사 계열은 정신) 1 방어 3 순발 4 사기 5 이동
    fn stat_change(&mut self, t: usize, k: u8, up: bool) {
        let k = if k == 0 && self.mental_class(t) { 2 } else { k };
        let s = if k == 5 { &mut self.units[t].mv_state } else { &mut self.units[t].state[k as usize] };
        *s = match (*s, up) {
            (3, true) => 6,
            (0..=3, true) => 3,
            (0..=3, false) => 0,
            (_, true) => 6,
            (_, false) => 3,
        };
    }

    /// 책략 성공률 (원작 FUN_0043d84f: (정신+사기) 비교 곡선 × 책략별 배율, 포박된 대상은 100)
    fn strat_rate_for(&self, a: usize, d: usize, sid: u8) -> u32 {
        // 혼란 상대에게는 반드시 성공 (원작 FUN_0043d84f: 비트 8, 해일·현혹 제외). 팔진도·회복·강행 등은 늘 100
        if self.units[d].status & status::CONFUSE != 0 && sid != 9 && sid != 21 || strategy::rate_always(sid) {
            return 100;
        }
        let base = self.strat_rate(a, d);
        match sid {
            9 | 21 => {
                if self.units[d].person < 0x1A || self.win_target == Some(self.units[d].person) { 0 } else { base / if sid == 9 { 3 } else { 2 } }
            }
            _ => {
                // 칠성검('4') 더하기, 백은방패('6')·풍신방패('7') 빼기 (원작 FUN_0043d84f)
                let mut r = base;
                if let Some(v) = self.sp(a, 0x34) {
                    r = (r + v as u32).min(100);
                }
                for code in [0x36, 0x37] {
                    if let Some(v) = self.sp(d, code) {
                        r = r.saturating_sub(v as u32);
                    }
                }
                // 유혹(0x14)은 무희계(병과 12)가 쓰면 명중률 1.5배
                let r = r * strategy::rate_scale(sid) / 100;
                if sid == 0x14 && self.units[a].job / 3 == 12 && self.units[a].job < 0x27 { (r * 3 / 2).min(100) } else { r }
            }
        }
    }

    fn strat_rate(&self, a: usize, d: usize) -> u32 {
        let (x, y) = (self.val(a, 2) + self.val(a, 4), (self.val(d, 2) + self.val(d, 4)).max(1));
        if x >= y * 2 {
            100
        } else if x >= y {
            (x - y) * 10 / y + 90
        } else if x >= y / 2 {
            (x - y / 2) * 30 / (y / 2).max(1) + 60
        } else {
            x.saturating_sub(y / 3) * 30 / (y / 3).max(1) + 30
        }
    }

    /// 책략 피해 (원작 FUN_0043e0ba)
    fn strat_damage(&mut self, a: usize, d: usize, sid: u8, pw: u32, cat: u8) -> i32 {
        let v = self.strat_damage_base(a, d, sid, pw, cat);
        let r = self.rand(7) as u32;
        let mut v = if r < 3 { v.saturating_sub(r) } else { v - 2 + r };
        if self.cheat {
            v = if self.units[a].side == Side::Enemy { 1 } else { v * 4 };
        }
        (v.max(1) as i32).min(self.units[d].hp.max(0))
    }

    /// 책략 피해, 난수 빼고 (원작 FUN_0043e0ba: 기본값 × 위력/10 → 병과 약점 → 무희계 유혹(0x14) ×2 → 부채·백은갑옷)
    fn strat_damage_base(&self, a: usize, d: usize, sid: u8, pw: u32, cat: u8) -> u32 {
        let (ia, id) = (self.val(a, 2), self.val(d, 2));
        let mut v = self.units[a].level.max(1) as u32 + 25;
        if ia < id {
            v = v.saturating_sub((id - ia) / 3);
        } else {
            v += (ia - id) / 3;
        }
        v = v * pw / 10;
        match self.units[d].job {
            0x27 | 0x2A | 0x2B => v = v * 11 / 10,
            0x31 | 0x32 => v = v * 13 / 10,
            _ => {}
        }
        if sid == 0x14 && self.units[a].job < 0x27 && self.units[a].job / 3 == 12 {
            v <<= 1;
        }
        // 오화신염선('/') 불 계통, 파초선('0') 바람 계통 +특수치 %, 백은갑옷(';') −특수치 % (원작 FUN_0043e0ba)
        if cat == 0 {
            if let Some(p) = self.sp(a, 0x2F) {
                v += v * p as u32 / 100;
            }
        }
        if cat == 2 {
            if let Some(p) = self.sp(a, 0x30) {
                v += v * p as u32 / 100;
            }
        }
        if let Some(p) = self.sp(d, 0x3B) {
            v -= v * p as u32 / 100;
        }
        v
    }

    /// 장비 경험치 (원작 FUN_00403cdd / FUN_00403de5 / FUN_00423923 / FUN_00423a3b): 기본치 × k / 10
    fn gear_exp(&mut self, who: usize, slot: usize, k: u32) {
        if self.units[who].side != Side::Player || k == 0 {
            return;
        }
        let items = self.items.clone();
        let e = self.units[who].off.gear_base(&items) * k / 10;
        if self.units[who].off.gain_gear_exp(&items, slot, e) {
            let (id, lv) = if slot == 0 { self.units[who].off.weapon } else { self.units[who].off.armor }.unwrap_or((0, 0));
            self.cast_log.push(format!("@{} 레벨 업! Lv{lv}", if slot == 0 { "무기" } else { "방어구" }));
            self.gearups.push_back(GearUp { u: who, slot: slot as u8, id, lv, t: 0 });
        }
    }

    fn weapon_stat(&self, u: usize) -> Option<u8> {
        self.units[u].off.weapon.and_then(|(id, _)| crate::officer::item_stat(&self.items, id))
    }

    /// 책략 효과 적용 (원작 FUN_00427cbf 의 책략별 갈래 → FUN_00424b40). 반환: 표시 글 (칸, 글).
    /// 대상마다 결과 연출 (실패 45, 능력·상태 표시) 은 post_fx 로 — 책략 연출 뒤에 차례로
    fn apply_strategy(&mut self, u: usize, sid: u8, cell: (i32, i32)) -> Vec<((i32, i32), String)> {
        let mut out = Vec::new();
        let Some(st) = self.strat(sid).cloned() else { return out };
        self.units[u].mp = (self.units[u].mp - self.strat_mp(u, sid)).max(0);
        self.post_fx.clear();
        let mid = |b: &Battle, t: usize| (b.units[t].x * CELL + CELL / 2, b.units[t].y * CELL + CELL / 2);
        let pos = |b: &Battle, t: usize| (b.units[t].x, b.units[t].y);
        // 날씨 (FUN_004261c7 → FUN_0044c36a): 맑음·흐림은 그 날씨인 첫 칸, 비는 비·호우·눈인 마지막 칸 (없으면 맑음 0 / 흐림 6=무작위).
        // 그 칸이 지금 칸이면 실패 (MEFF 45), 아니면 SE_M_34 와 함께 바뀜. 경험치 20
        if let Effect::Weather(k) = strategy::effect(sid) {
            let tbl = WEATHER[(self.weather_kind as usize).min(4)];
            let to = if k < 2 { (0..6).find(|&i| tbl[i] == k).unwrap_or(6) } else { (0..6).rev().find(|&i| tbl[i] >= 2).unwrap_or(0) } as u8;
            if to == self.weather_pos {
                self.post_fx.push((45, vec![mid(self, u)]));
                out.push((pos(self, u), "실패".to_string()));
            } else {
                self.sounds.push("SE_M_34.WAV".into());
                if let Some(f) = self.set_weather(to) {
                    self.post_fx.push((f, vec![self.weather_fx_at()]));
                }
                out.push((pos(self, u), WEATHER_NAME[self.weather() as usize].to_string()));
            }
            if self.weapon_stat(u) == Some(2) {
                self.gear_exp(u, 0, 2);
            }
            self.strat_exp(u, 20);
            return out;
        }
        let victims = self.strat_victims(u, sid, cell);
        // 책략 경험치 (원작 FUN_00423593 → FUN_004255a5): 대상마다 계산해 가장 큰 값 × 장비 기본치/10, 조조군만
        let mut best_exp: u32 = 0;
        // 시전자 무기 경험치 (정신 무기만): 대상 레벨이 낮으면 2, 아니면 3
        if self.weapon_stat(u) == Some(2) {
            let lu = self.units[u].level;
            let k = if !victims.is_empty() && victims.iter().all(|&t| self.units[t].level < lu) { 2 } else { 3 };
            self.gear_exp(u, 0, k);
        }
        match sid {
            // 청룡 (FUN_00427536): 대상 가운데 산 부대를 무작위로 골라 5번 — 타격마다 MEFF 22
            64 => {
                let mut pool = victims.clone();
                let mut n = 0;
                while n < 5 && !pool.is_empty() {
                    let k = self.rand(pool.len() as i32) as usize;
                    let t = pool[k];
                    if self.units[t].hp <= 0 {
                        pool.swap_remove(k);
                        continue;
                    }
                    n += 1;
                    self.post_fx.push((22, vec![mid(self, t)]));
                    let (txt, e, fx) = self.strat_hit(u, t, sid, Effect::Damage(strategy::power(64)), st.cat);
                    if let Some(f) = fx {
                        self.post_fx.push((f, vec![mid(self, t)]));
                    }
                    best_exp = best_exp.max(e);
                    out.push((pos(self, t), txt));
                }
            }
            // 현무 (FUN_00426ea8): 맵의 모든 부대에 7가지 중 하나 — 혼란·포박·봉책·독·능력 모두 내림·모두 올림(이동 포함)·HP 다 채움. 부대마다 SE_M_24
            66 => {
                for &t in &victims {
                    let txt = match self.rand(7) {
                        0 => self.set_status(t, status::CONFUSE),
                        1 => self.set_status(t, status::PARALYZE),
                        2 => self.set_status(t, status::SEAL),
                        3 => self.set_status(t, status::POISON),
                        4 => self.strat_hit(u, t, sid, Effect::BuffAll(false, false), st.cat).0,
                        5 => self.strat_hit(u, t, sid, Effect::BuffAll(true, true), st.cat).0,
                        _ => self.strat_hit(u, t, sid, Effect::HealFull, st.cat).0,
                    };
                    self.sounds.push("SE_M_24.WAV".into());
                    best_exp = best_exp.max(self.small_exp(u, t));
                    out.push((pos(self, t), txt));
                }
            }
            // 팔진도 (FUN_00426574): 대상마다 8가지 중 하나, 결과별로 MEFF (피해 8 혼란 25 포박 26 봉책 27 독 23 모두 내림 33 모두 올림 17 회복 10)
            0x26 => {
                let mut groups: [Vec<(i32, i32)>; 8] = Default::default();
                let mut after = Vec::new();
                for &t in &victims {
                    let k = self.rand(8) as usize;
                    let eff = match k {
                        0 => Effect::Damage(strategy::power(0x26)),
                        1 => Effect::Status(status::CONFUSE, 0),
                        2 => Effect::Status(status::PARALYZE, 0),
                        3 => Effect::Status(status::SEAL, 0),
                        4 => Effect::Status(status::POISON, strategy::power(0x21)),
                        5 => Effect::BuffAll(false, false),
                        6 => Effect::BuffAll(true, false),
                        _ => Effect::HealFull,
                    };
                    groups[k].push(mid(self, t));
                    let (txt, e, fx) = self.strat_hit(u, t, sid, eff, st.cat);
                    if let Some(f) = fx {
                        after.push((f, vec![mid(self, t)]));
                    }
                    best_exp = best_exp.max(e);
                    out.push((pos(self, t), txt));
                }
                for (k, m) in [8u8, 25, 26, 27, 23, 33, 17, 10].into_iter().enumerate() {
                    if !groups[k].is_empty() {
                        self.post_fx.push((m, std::mem::take(&mut groups[k])));
                    }
                }
                self.post_fx.extend(after);
            }
            _ => {
                let eff = strategy::effect(sid);
                for &t in &victims {
                    let (txt, e, fx) = self.strat_hit(u, t, sid, eff, st.cat);
                    if let Some(f) = fx {
                        self.post_fx.push((f, vec![mid(self, t)]));
                    }
                    best_exp = best_exp.max(e);
                    out.push((pos(self, t), txt));
                }
            }
        }
        self.strat_exp(u, best_exp);
        out
    }

    /// 책략 경험치 반영 (조조군만, × 장비 기본치/10) + 레벨업 줄 세우기
    fn strat_exp(&mut self, u: usize, best: u32) {
        if self.units[u].side == Side::Player && best > 0 {
            let items = self.items.clone();
            let jobs = self.jobs.clone();
            let e = self.units[u].off.gear_base(&items) * best / 10;
            self.units[u].off.gain_exp(&jobs, e);
        }
        let un = &self.units[u];
        if un.off.level as i32 > un.level {
            let lv = un.off.level as i32;
            self.levelups.push_back((u, lv));
        }
    }

    /// 작은 경험치 (원작 FUN_00423593): 대상 레벨이 높으면 10+4×차 (최대 100), 아니면 10−차/2 (최소 5)
    fn small_exp(&self, u: usize, t: usize) -> u32 {
        let (lc, lt) = (self.units[u].level.max(1) as u32, self.units[t].level.max(1) as u32);
        if lc < lt { ((lt - lc) * 4 + 10).min(100) } else { 10u32.saturating_sub((lc - lt) >> 1).max(5) }
    }

    /// 회복 (원작 FUN_0043e658): 작은 정신/10+40, 큰 정신/2+70. 대상 사기/200 확률로 +5+0..5. 표시 글
    fn strat_heal(&mut self, u: usize, t: usize, big: bool) -> String {
        let i = self.val(u, 2) as i32;
        let mut h = if big { i / 2 + 70 } else { i / 10 + 40 };
        if (self.rand(200) as u32) < self.val(t, 4) {
            h += 5 + self.rand(6);
        }
        let un = &mut self.units[t];
        let h = h.min(un.max_hp - un.hp).max(0);
        un.hp += h;
        format!("+{h}")
    }

    /// 상태이상 걸기 (원작 FUN_004234bd). 표시 글
    fn set_status(&mut self, t: usize, bit: u8) -> String {
        self.units[t].status |= bit;
        match bit {
            status::POISON => "독",
            status::CONFUSE => "혼란",
            status::PARALYZE => "포박",
            _ => "봉책",
        }
        .to_string()
    }

    /// 대상 하나에 효과 (원작 FUN_00424b40 의 결과 코드별 처리). 반환: (표시 글, 경험치, 결과 연출)
    fn strat_hit(&mut self, u: usize, t: usize, sid: u8, eff: Effect, cat: u8) -> (String, u32, Option<u8>) {
        let hostile = self.units[t].side.hostile(self.units[u].side);
        let small = self.small_exp(u, t);
        let hp0 = self.units[t].hp;
        // 성공 판정 (FUN_0043d5c0 → FUN_0043d84f). 기합·명상·패기·팔진도·현무는 판정 없음 (팔진도 독 피해는 0x21 로 판정)
        let cheat = self.cheat && self.units[u].side != Side::Enemy;
        let roll = |b: &mut Self, rs: u8| matches!(rs, 0x26 | 61 | 62 | 63 | 66) || cheat || (b.rand(100) as u32) < b.strat_rate_for(u, t, rs);
        let mut dmg = 0;
        let mut fx = None;
        let fail = "실패".to_string();
        let text = match eff {
            // 피해 (FUN_004257d6 → FUN_0043e0ba: 판정에 실패하면 0 → 실패 연출)
            Effect::Damage(pw) => {
                if sid == 0x26 || roll(self, sid) {
                    dmg = self.strat_damage(u, t, sid, pw, cat);
                }
                if dmg > 0 { format!("{dmg}") } else { fx = Some(45); fail }
            }
            Effect::Instant => {
                if roll(self, sid) {
                    dmg = self.units[t].hp.max(0);
                }
                if dmg > 0 { format!("{dmg}") } else { fx = Some(45); fail }
            }
            Effect::MpDamage(pw) => {
                let m = if roll(self, sid) { self.strat_damage(u, t, sid, pw, cat).max(1).min(self.units[t].mp) } else { 0 };
                self.units[t].mp -= m;
                // 첩보(0x16): 빼앗은 MP 만큼 시전자 MP 회복 (원작 FUN_004255a5)
                if sid == 0x16 && m > 0 && u != t {
                    let mp_max = self.units[u].off.mp_max(&self.items) as i32;
                    let gain = m.min(mp_max - self.units[u].mp).max(0);
                    self.units[u].mp += gain;
                }
                if m > 0 { format!("MP-{m}") } else { fx = Some(45); fail }
            }
            // 상태이상 (FUN_00425be1): 피해(위력 있으면, 따로 판정)와 상태 판정이 따로. 상태는 피해로 쓰러지지 않을 때만
            Effect::Status(bit, pw) => {
                let rs = if sid == 0x26 { 0x21 } else { sid };
                if pw > 0 && roll(self, rs) {
                    dmg = self.strat_damage(u, t, rs, pw, cat);
                }
                let ok = sid == 0x26 || roll(self, sid);
                let mut txt = if dmg > 0 { format!("{dmg}") } else { String::new() };
                if ok && dmg < hp0 {
                    let n = self.set_status(t, bit);
                    fx = strategy::result_fx(eff);
                    txt = if txt.is_empty() { n } else { format!("{txt} {n}") };
                } else if dmg == 0 {
                    fx = Some(45);
                    txt = fail;
                }
                txt
            }
            // 능력 올림·내림 (FUN_004259f3)
            Effect::Buff(k, up) => {
                if roll(self, sid) {
                    self.stat_change(t, k, up);
                    fx = strategy::result_fx(eff);
                    let names = ["공격", "방어", "정신", "순발", "사기", "이동"];
                    let k = if k == 0 && self.mental_class(t) { 2 } else { k };
                    format!("{}{}", names[k as usize], if up { "↑" } else { "↓" })
                } else {
                    fx = Some(45);
                    fail
                }
            }
            Effect::BuffAll(up, mv) => {
                for k in [3, 4, 0, 1] {
                    self.stat_change(t, k, up);
                }
                if mv {
                    self.stat_change(t, 5, up);
                }
                if sid != 66 {
                    fx = strategy::result_fx(eff);
                }
                (if up { "능력↑" } else { "능력↓" }).to_string()
            }
            // 회복 (FUN_0043e658): 작은 정신/10+40, 큰 정신/2+70. 대상 사기/200 확률로 +5+0..5
            Effect::Heal(big) => self.strat_heal(u, t, big),
            // 백호: 판정 (늘 100) 뒤 큰 회복 + 상태이상 치료
            Effect::Byakko => {
                if roll(self, sid) {
                    self.units[t].status = 0;
                    self.strat_heal(u, t, true)
                } else {
                    fail
                }
            }
            Effect::HealFull => {
                let un = &mut self.units[t];
                let h = (un.max_hp - un.hp).max(0);
                un.hp += h;
                format!("+{h}")
            }
            // 조언·헌책: 그 책략의 MP 만큼 (최대 MP 까지)
            Effect::MpGift => {
                let n = self.strat(sid).map_or(0, |s| s.mp as i32);
                let items = self.items.clone();
                let un = &mut self.units[t];
                let m = n.min(un.off.mp_max(&items) as i32 - un.mp).max(0);
                un.mp += m;
                format!("MP+{m}")
            }
            Effect::Cure => {
                if roll(self, sid) {
                    self.units[t].status = 0;
                    fx = strategy::result_fx(eff);
                    "회복".to_string()
                } else {
                    fx = Some(45);
                    fail
                }
            }
            // 회귀: 행동을 마친 부대가 한 번 더 (FUN_00406a10(부대, 6), 원작 DAT_004be984 = 1)
            Effect::ReAct => {
                if roll(self, sid) {
                    self.units[t].acted = false;
                    self.ai_dirty = true;
                    fx = strategy::result_fx(eff);
                    "재행동".to_string()
                } else {
                    fx = Some(45);
                    fail
                }
            }
            // 명상 (FUN_00426404): HP 를 min(HP−1, 50) 만큼 쓰고 그 절반을 MP 로 (최대 MP 까지)
            Effect::Meditate => {
                let items = self.items.clone();
                let un = &mut self.units[t];
                let cost = if un.hp < 51 { un.hp - 1 } else { 50 };
                let m = (cost / 2).min(un.off.mp_max(&items) as i32 - un.mp).max(0);
                un.hp -= cost;
                un.mp += m;
                format!("MP+{m}")
            }
            Effect::Weather(_) | Effect::Genbu | Effect::None => String::new(),
        };
        if dmg > 0 {
            self.units[t].hp -= dmg.min(self.units[t].hp.max(0));
            // 유혹(0x14): 적에게 준 피해만큼 시전자 HP 흡수 (원작 FUN_004255a5)
            if sid == 0x14 && u != t {
                let gain = dmg.min(self.units[u].max_hp - self.units[u].hp).max(0);
                self.units[u].hp += gain;
            }
            if hostile {
                // 맞은 쪽 방어구 경험치: 시전자 레벨이 낮으면 3, 아니면 4
                let k = if self.units[u].level < self.units[t].level { 3 } else { 4 };
                self.gear_exp(t, 1, k);
            }
        }
        // 적: 피해 책략으로 쓰러뜨리면 큰 값 (승리 목표 장수면 2배), 그 외 작은 값
        let damage_kind = matches!(sid, 0..=0x15 | 0x21..=0x24 | 0x26 | 0x40 | 0x41);
        let e = if hostile && damage_kind && sid != 0x16 && dmg > 0 && dmg >= hp0 {
            let (lc, lt) = (self.units[u].level.max(1) as u32, self.units[t].level.max(1) as u32);
            let k = if lc < lt { ((lt - lc) * 8 + 32).min(200) } else { 32u32.saturating_sub((lc - lt) * 4).max(10) };
            if self.win_target == Some(self.units[t].person) { k * 2 } else { k }
        } else {
            small
        };
        (text, e, fx)
    }

    /// 책략 연출. 끝나면 true (원작 FUN_004021bc: 연출을 단계마다 그리고, 표지 1 단계에서 효과)
    pub fn cast_step(&mut self, u: usize, sid: u8, cell: (i32, i32), t: u32) -> bool {
        if t == 0 {
            self.popup = None;
            self.units[u].pose = Some(6);
            self.cast_fx = self.strat_area_cells(u, sid, cell);
            let name = self.strat(sid).map(|s| s.name.clone()).unwrap_or_default();
            self.cast_log.push(name.clone());
            self.message = Some((name, 40));
            self.cast_applied = false;
            self.cast_end = None;
            if cell.0 * CELL < self.cam.0 + 48 || cell.0 * CELL > self.cam.0 + 544 || cell.1 * CELL < self.cam.1 + 48 || cell.1 * CELL > self.cam.1 + 384 {
                self.focus(cell.0, cell.1);
            }
            self.cast_stages.clear();
            let id = super::fx::STRATEGY_FX.get(sid as usize).copied().unwrap_or(255);
            if id != 255 {
                let mid = |(x, y): (i32, i32)| (x * CELL + CELL / 2, y * CELL + CELL / 2);
                let at: Vec<(i32, i32)> = self.strat_victims(u, sid, cell).iter().map(|&i| mid((self.units[i].x, self.units[i].y))).collect();
                if id >= 100 {
                    // 원작 FUN_00423b57: MCALL 은 첫 대상 자리 (현무·백호는 화면 가운데), 이어서 대상마다 MEFF
                    let first = if matches!(sid, 0x42 | 0x43) { (self.cam.0 + 320, self.cam.1 + 240) } else { at.first().copied().unwrap_or(mid(cell)) };
                    self.fx_req = Some((id, vec![first]));
                    let follow = match sid {
                        3 => Some(1),
                        8 => Some(3),
                        0xD => Some(5),
                        0x12 => Some(7),
                        0x41 => Some(0x39),
                        0x43 => Some(10),
                        _ => None,
                    };
                    if let Some(m) = follow.filter(|_| !at.is_empty()) {
                        self.cast_stages.push_back((m, at));
                    }
                } else {
                    self.fx_req = Some((id, if at.is_empty() { vec![mid(cell)] } else { at }));
                }
            }
        }
        if self.fx_req.is_some() {
            return false;
        }
        if self.cast_end.is_none() {
            if let Some(mut f) = self.fx.take() {
                if f.sound_now() {
                    self.sounds.push(format!("SE_M_{:02}.WAV", f.sound));
                }
                // 효과는 마지막 연출의 표지 단계에서. 팔진도·청룡·현무는 MCALL 이 끝나면 결과를 정하고 결과별 연출 (post_fx)
                let late = matches!(sid, 0x26 | 0x40 | 0x42);
                let hit = self.cast_stages.is_empty() && !late && (f.hit_now() || !f.has_hit() && f.step == 1);
                let done = f.advance();
                if (hit || done && late) && !self.cast_applied {
                    self.cast_apply(u, sid, cell);
                }
                if done && !self.cast_stages.is_empty() {
                    self.fx_req = self.cast_stages.pop_front();
                    return false;
                }
                if done {
                    if !self.cast_applied {
                        self.cast_apply(u, sid, cell);
                    }
                    self.cast_nums.clear();
                    self.cast_end = Some(t);
                } else {
                    self.fx = Some(f);
                    return false;
                }
            } else {
                // 연출 없음: 예전 시간표
                if t >= 14 && !self.cast_applied {
                    self.cast_apply(u, sid, cell);
                }
                if t < 30 {
                    return false;
                }
                // 날씨 띠·실패 같은 뒤 연출
                if let Some(n) = self.cast_stages.pop_front() {
                    self.fx_req = Some(n);
                    return false;
                }
                self.cast_nums.clear();
                self.cast_end = Some(t);
            }
        }
        // 창이 다 보일 때까지 (여럿이면 차례로, 콩주머니 발동 시 피해 창 직후 콩 사용 연출·회복 창)
        if self.step_bean_anim() {
            return false;
        }
        if self.dmg_win.is_none() && !self.dmg_queue.is_empty() {
            self.cast_nums.clear();
            self.dmg_win = self.dmg_queue.pop_front();
            return false;
        }
        if self.dmg_win.as_ref().is_some_and(|w| w.t < 40) {
            return false;
        }
        if let Some(bean) = self.dmg_win.as_mut().and_then(|w| w.after_bean.take()) {
            self.dmg_win = None;
            self.bean_queue.push_back(bean);
            let _ = self.step_bean_anim();
            return false;
        }
        if let Some(n) = self.dmg_queue.pop_front() {
            self.dmg_win = Some(n);
            return false;
        }
        self.dmg_win = None;
        if self.run_levelup() {
            return false;
        }
        self.cast_nums.clear();
        self.units[u].pose = None;
        self.cast_fx.clear();
        // 쓰러진 부대는 사건 검사 뒤 퇴각 (retreat_fallen)
        true
    }

    fn cast_apply(&mut self, u: usize, sid: u8, cell: (i32, i32)) {
        self.cast_applied = true;
        self.last_actor = Some(u);
        let before: Vec<(i32, i32)> = self.units.iter().map(|x| (x.hp, x.mp)).collect();
        let (ex0, lv0) = (self.units[u].off.exp, self.units[u].off.level);
        let (wex0, wlv0) = (self.units[u].off.gear_exp[0].min(100) as i32, self.units[u].off.weapon.map(|w| w.1));
        let cost = self.strat_mp(u, sid).min(self.units[u].mp);
        let res = self.apply_strategy(u, sid, cell);
        self.cast_log.push(format!("@  결과 {} (날씨 {})", res.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join(", "), WEATHER_NAME[self.weather() as usize]));
        let post = std::mem::take(&mut self.post_fx);
        self.cast_stages.extend(post);
        // 시전자가 대상이면 (명상·자기 회복) MP 소모를 빼고 바뀐 값을 창으로
        let mut before = before;
        before[u].1 -= cost;
        // 맞는 순간 대상 칸에 양 (HP 변화, 없으면 MP 변화; 유혹·첩보 흡수분은 대상 피해 뒤에 창으로 표시 — 원작 FUN_0042459c → FUN_00451ad1)
        self.cast_nums = (0..self.units.len())
            .filter_map(|i| {
                if i == u && matches!(sid, 0x14 | 0x16) {
                    return None;
                }
                let b = before.get(i)?;
                let (dh, dm) = (self.units[i].hp.max(0) - b.0.max(0), self.units[i].mp - b.1);
                if dh != 0 {
                    Some((i, dh.abs(), false))
                } else if dm != 0 {
                    Some((i, dm.abs(), true))
                } else {
                    None
                }
            })
            .collect();
        // 값이 바뀐 대상 부대마다 창 (원작 FUN_00424b40: 대상마다 피해 창 → 콩주머니 자동 사용)
        let changed: Vec<usize> = (0..self.units.len())
            .filter(|&i| i != u && before.get(i).is_some_and(|b| *b != (self.units[i].hp, self.units[i].mp)))
            .collect();
        for &i in &changed {
            let hp_hit = self.units[i].hp.max(0);
            let mp_hit = self.units[i].mp;
            let ex = self.units[i].off.exp.min(100) as i32;
            let bean = if self.units[i].hp < before[i].0 && self.units[i].hp > 0 { self.trigger_bean(i) } else { None };
            let mut w = self.make_dmg_win(i, (before[i].0, hp_hit), (before[i].1, mp_hit), (ex, ex));
            w.after_bean = bean;
            self.dmg_queue.push_back(w);
        }
        // 시전자 창 (원작 FUN_004255a5 → FUN_00452964): 유혹·첩보·명상·자기 회복 등으로 HP/MP 가 바뀌었거나
        // 조조군 경험치(무기 경험치 포함)가 올랐을 때 대상 창들 다음에 한 창으로 한 번만 표시
        let wex1 = if self.units[u].off.weapon.map(|w| w.1) > wlv0 || self.units[u].off.gear_exp[0] == 0xFF {
            100
        } else {
            self.units[u].off.gear_exp[0].min(100) as i32
        };
        let caster_changed = before.get(u).is_some_and(|b| *b != (self.units[u].hp, self.units[u].mp));
        let lv_exp_up = (self.units[u].off.exp, self.units[u].off.level) != (ex0, lv0);
        let caster_exp = self.units[u].side == Side::Player && (lv_exp_up || wex1 != wex0);
        let caster_win = (caster_changed || caster_exp).then(|| {
            let hp_u = self.units[u].hp.max(0);
            let mp_u = self.units[u].mp;
            let bean = if self.units[u].hp < before[u].0 && self.units[u].hp > 0 && sid != 62 { self.trigger_bean(u) } else { None };
            let un = &self.units[u];
            let ex_pair = if caster_exp && lv_exp_up {
                let to = if un.off.level > lv0 || un.off.exp == 0xFF { 100 } else { un.off.exp.min(100) as i32 };
                (ex0.min(100) as i32, to)
            } else {
                let ex = un.off.exp.min(100) as i32;
                (ex, ex)
            };
            let mut w = self.make_dmg_win(u, (before[u].0, hp_u), (before[u].1, mp_u), ex_pair);
            w.wex = (wex0, wex1);
            w.after_bean = bean;
            w
        });
        self.dmg_queue.extend(caster_win);
        // 숫자는 이미 칸 위에 떴으므로 (cast_nums) 효과 없음·빗나감 같은 글만 띄움
        let is_num_txt = |t: &str| {
            t.is_empty() || t.starts_with('+') || t.starts_with('-') || t.starts_with("MP") || t.chars().next().is_some_and(|c| c.is_ascii_digit())
        };
        if !changed.is_empty() || caster_changed {
            // 창은 연출이 끝난 뒤 (원작: 연출 → FUN_00452964)
            if let Some(((x, y), txt)) = res.iter().find(|(_, t)| !is_num_txt(t)) {
                self.popup = Some((x * CELL + 4 - self.cam.0, y * CELL - 8 - self.cam.1, txt.clone(), 30));
            }
            return;
        }
        if let Some(((x, y), txt)) = res.iter().find(|(_, t)| !is_num_txt(t)) {
            self.popup = Some((x * CELL + 4 - self.cam.0, y * CELL - 8 - self.cam.1, txt.clone(), 30));
        }
    }

    /// 차례 시작: 상태이상 (독 피해, 회복 확률 — 원작 FUN_0043e8e6)
    /// 상태 변화 연출 줄 세우기 (원작 FUN_0044080f: 혼란 48 독 49 포박 50 봉책 51 회복 44,
    /// 능력 내림 공·정 39 방 40 순 41 사 42 / 올림 34 35 34 36 37)
    pub fn queue_status_fx(&mut self, u: usize, id: u8) {
        let un = &self.units[u];
        if !un.visible {
            return;
        }
        self.fx_queue.push_back((id, vec![(un.x * CELL + CELL / 2, un.y * CELL + CELL / 2)], None));
    }

    /// 줄 선 연출 하나 시작 (원작 FUN_0044080f: 그 부대 쪽으로 화면 이동 → 재생). 없으면 false
    pub fn next_status_fx(&mut self) -> bool {
        self.apply_fx_after();
        let Some((id, c, eff)) = self.fx_queue.pop_front() else { return false };
        self.fx_after = eff;
        if let Some(&(x, y)) = c.first() {
            if x < self.cam.0 + 48 || x > self.cam.0 + 592 || y < self.cam.1 + 48 || y > self.cam.1 + 432 {
                self.focus(x / CELL, y / CELL);
            }
        }
        self.fx_req = Some((id, c));
        true
    }

    /// 연출에 딸린 변화 적용
    pub fn apply_fx_after(&mut self) {
        if let Some(e) = self.fx_after.take() {
            if let Some(un) = self.units.get_mut(e.u) {
                un.status = (un.status | e.set) & !e.clear;
                if let Some((k, v)) = e.stat {
                    un.state[k] = v;
                }
            }
        }
    }

    /// 변화가 딸린 연출 줄 세우기 (연출이 없으면 바로 적용)
    pub fn queue_effect(&mut self, id: Option<u8>, e: FxEffect) {
        let un = &self.units[e.u];
        match id.filter(|_| un.visible) {
            Some(id) => self.fx_queue.push_back((id, vec![(un.x * CELL + CELL / 2, un.y * CELL + CELL / 2)], Some(e))),
            None => {
                self.fx_after = Some(e);
                self.apply_fx_after();
            }
        }
    }

    /// 상태이상 걸기 연출 번호 (원작: 2→50, 4→51, 8→48, 0x10→49, 높은 비트 우선)
    pub fn status_fx_id(bits: u8) -> Option<u8> {
        [(0x10u8, 49u8), (8, 48), (4, 51), (2, 50)].into_iter().find(|(b, _)| bits & b != 0).map(|x| x.1)
    }

    /// 능력 상태 연출 번호 (종류, 올림?)
    pub fn stat_fx_id(k: u8, up: bool) -> u8 {
        let (down, upn) = match k {
            0 | 2 => (39, 34),
            1 => (40, 35),
            3 => (41, 36),
            _ => (42, 37),
        };
        if up { upn } else { down }
    }

    pub fn make_dmg_win(&self, u: usize, hp: (i32, i32), mp: (i32, i32), ex: (i32, i32)) -> DmgWin {
        let un = &self.units[u];
        let we = un.off.gear_exp[0].min(100) as i32;
        let ae = un.off.gear_exp[1].min(100) as i32;
        DmgWin { u, hp, mp, ex, wex: (we, we), aex: (ae, ae), t: 0, slow: false, note: None, after_bean: None }
    }

    pub fn start_side(&mut self, side: Side) {
        // 원작 FUN_00450dd9: 조조군 차례 시작 때 0..0x22 (조조군 + 우군) 를 함께 회복 처리, 적군은 적군 차례 시작 때 (FUN_004508a8)
        let idx: Vec<usize> = self
            .units
            .iter()
            .enumerate()
            .filter(|(_, u)| u.visible && u.hp > 0 && (u.side == side || (side == Side::Player && u.side == Side::Ally)))
            .map(|(i, _)| i)
            .collect();
        self.turn_steps.clear();
        self.turn_hold = 0;
        let mut poisoned = Vec::new();
        for &i in &idx {
            // 상태이상 회복 (원작 FUN_0043e8e6): 확률 = 기본 사기 (태평청령서 0x14 면 100).
            // 포박·봉책·독은 그 확률, 혼란은 max(10, 사기−15) (100 이면 확실)
            let cure = if self.sp(i, 0x14).is_some() { 100 } else { self.units[i].off.base[4] as i32 };
            let mut cleared = 0u8;
            // 군악대 (원작 FUN_0043e8e6 → FUN_0043f218): 둘레 8칸에 같은 편 병과 12 가 있으면 상태이상 모두 풀림
            let (x, y) = (self.units[i].x, self.units[i].y);
            let band = self.units[i].status != 0
                && (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))).filter(|&d| d != (0, 0)).any(|(dx, dy)| {
                    self.at(x + dx, y + dy).is_some_and(|o| !self.units[o].side.hostile(self.units[i].side) && self.units[o].job < 0x27 && self.units[o].job / 3 == 12)
                });
            if band {
                cleared = self.units[i].status;
                self.queue_effect(Some(44), FxEffect { u: i, set: 0, clear: cleared, stat: None });
            }
            for bit in [status::PARALYZE, status::SEAL, status::CONFUSE, status::POISON] {
                if cleared & bit != 0 {
                    continue;
                }
                if self.units[i].status & bit == 0 {
                    continue;
                }
                let c = if bit == status::CONFUSE && cure != 100 { (cure - 15).max(10) } else { cure };
                if self.rand(100) < c {
                    // 회복 연출 뒤 풀림 (원작 FUN_0045ca55(..., 6, 0x80|비트, 1) → MEFF 44)
                    cleared |= bit;
                    self.queue_effect(Some(44), FxEffect { u: i, set: 0, clear: bit, stat: None });
                }
            }
            if self.units[i].status & !cleared & status::POISON != 0 && self.units[i].hp > 1 {
                poisoned.push(i);
            }
            // 능력 상태 복귀 (원작 FUN_0043ea85, 이동 포함 6가지): 0·1 → 한 칸 오름, 5 이상 → 한 칸 내림,
            // 4 → 사기에 따른 확률(사기 51 미만 60−사기 %, 그 외 10 %)로 보통, 2 → 기본 사기 % (태평청령서면 100 — FUN_0043e848(부대, 1)) 로 보통
            let morale = self.units[i].off.base[4] as i32;
            let up_chance = if morale < 51 { (60 - morale).max(0) } else { 10 };
            let down_chance = cure;
            for k in 0..6 {
                let r = self.rand(100);
                let un = &mut self.units[i];
                let st = if k == 5 { &mut un.mv_state } else { &mut un.state[k] };
                match *st {
                    0 | 1 => *st += 1,
                    4 if r < up_chance => *st = 3,
                    2 if r < down_chance => *st = 3,
                    5.. => *st -= 1,
                    _ => {}
                }
            }
        }
        // 원작 FUN_00450dd9 / FUN_004508a8 순서: 독 피해(FUN_0044ffb8) 먼저, 그다음 지형·아이템 회복·경험치(FUN_0043eeed)를 한 장수씩 포커스해 표시
        for i in poisoned {
            self.turn_steps.push_back(TurnStep::Poison(i));
        }
        for i in idx {
            self.turn_steps.push_back(TurnStep::Recover(i));
        }
    }

    /// 턴 시작 독·지형·아이템 회복 및 경험치를 한 장수씩 포커스해 보여 줌 (진행 중이면 true)
    pub fn step_turn_events(&mut self) -> bool {
        if self.dmg_win.is_some() {
            if self.dmg_win.as_ref().is_some_and(|w| w.t < self.turn_hold) {
                return true;
            }
            self.dmg_win = None;
        }
        if self.run_levelup() {
            return true;
        }
        while let Some(step) = self.turn_steps.pop_front() {
            match step {
                TurnStep::Poison(i) => {
                    let Some(un) = self.units.get(i) else { continue };
                    if !un.visible || un.hp <= 1 || un.status & status::POISON == 0 {
                        continue;
                    }
                    let (x, y, hp0, max_hp, side) = (un.x, un.y, un.hp, un.max_hp, un.side);
                    let d = (max_hp / 10).max(1).min(hp0 - 1);
                    self.units[i].hp -= d;
                    self.cursor = (x, y);
                    self.focus(x, y);
                    let mp = self.units[i].mp;
                    let ex = self.units[i].off.exp.min(100) as i32;
                    let mut w = self.make_dmg_win(i, (hp0, hp0 - d), (mp, mp), (ex, ex));
                    w.slow = true;
                    self.dmg_win = Some(w);
                    self.turn_hold = if self.cheat { 6 } else if side == Side::Enemy { 36 } else { 54 };
                    return true;
                }
                TurnStep::Recover(i) => {
                    let Some(un) = self.units.get(i) else { continue };
                    if !un.visible || un.hp <= 0 {
                        continue;
                    }
                    let (x, y) = (un.x, un.y);
                    // 지형 회복 (원작 FUN_0043eeed / FUN_0043f1c1): 지형 0x12 25 %, 0x13·0x14·0x16 20 %, 0x15 15 %
                    let pct = match self.terr(x, y) {
                        0x12 => 25,
                        0x13 | 0x14 | 0x16 => 20,
                        0x15 => 15,
                        _ => 0,
                    };
                    let max_hp = self.units[i].max_hp;
                    let mut heal = max_hp * pct / 100;
                    // 청낭서(0x12): 최대 HP / 특수치, 태평요술서(0x13): MP + 특수치
                    if let Some(v) = self.sp(i, 0x12).filter(|&v| v > 0) {
                        heal += max_hp / v as i32;
                    }
                    let mp_add = self.sp(i, 0x13).map_or(0, |v| v as i32);
                    let items = self.items.clone();
                    let un = &self.units[i];
                    let heal = heal.min(un.max_hp - un.hp).max(0);
                    let mp_add = mp_add.min(un.off.mp_max(&items) as i32 - un.mp).max(0);
                    // 손자병법서(0x15)·육도(0x16)·삼략(0x17): 기본치×특수치/10 만큼 경험치·무기·방어구 경험치 (조조군만, 원작 FUN_0043eeed / FUN_00452016)
                    let mut exp_gain = 0u32;
                    let (mut wk, mut ak) = (0u32, 0u32);
                    let (mut wexp_gain, mut aexp_gain) = (0u32, 0u32);
                    if un.side == Side::Player {
                        let base = un.off.gear_base(&items);
                        if un.level < 50 && un.off.exp != 0xFF {
                            if let Some(v) = self.sp(i, 0x15) {
                                exp_gain = base * v as u32 / 10;
                            }
                        }
                        if let Some((wid, wlv)) = un.off.weapon {
                            if wlv < Officer::gear_max(&items, wid) && un.off.gear_exp[0] != 0xFF {
                                if let Some(v) = self.sp(i, 0x16) {
                                    wk = v as u32;
                                    wexp_gain = base * wk / 10;
                                }
                            }
                        }
                        if let Some((aid, alv)) = un.off.armor {
                            if alv < Officer::gear_max(&items, aid) && un.off.gear_exp[1] != 0xFF {
                                if let Some(v) = self.sp(i, 0x17) {
                                    ak = v as u32;
                                    aexp_gain = base * ak / 10;
                                }
                            }
                        }
                    }
                    if heal == 0 && mp_add == 0 && exp_gain == 0 && wexp_gain == 0 && aexp_gain == 0 {
                        continue;
                    }
                    let (hp0, mp0, side) = (un.hp, un.mp, un.side);
                    let (ex0, lv0) = (un.off.exp.min(100) as i32, un.off.level);
                    let (wex0, wlv0) = (un.off.gear_exp[0].min(100) as i32, un.off.weapon.map(|w| w.1));
                    let (aex0, alv0) = (un.off.gear_exp[1].min(100) as i32, un.off.armor.map(|a| a.1));
                    self.units[i].hp += heal;
                    self.units[i].mp += mp_add;
                    if exp_gain > 0 {
                        let jobs = self.jobs.clone();
                        let ups = self.units[i].off.gain_exp(&jobs, exp_gain);
                        if ups > 0 {
                            let lv = self.units[i].off.level as i32;
                            self.levelups.push_back((i, lv));
                        }
                    }
                    if wk > 0 {
                        self.gear_exp(i, 0, wk);
                    }
                    if ak > 0 {
                        self.gear_exp(i, 1, ak);
                    }
                    self.cursor = (x, y);
                    self.focus(x, y);
                    let un = &self.units[i];
                    let ex1 = if un.off.level > lv0 || un.off.exp == 0xFF { 100 } else { un.off.exp as i32 };
                    let wex1 = if un.off.weapon.map(|w| w.1) > wlv0 || un.off.gear_exp[0] == 0xFF { 100 } else { un.off.gear_exp[0] as i32 };
                    let aex1 = if un.off.armor.map(|a| a.1) > alv0 || un.off.gear_exp[1] == 0xFF { 100 } else { un.off.gear_exp[1] as i32 };
                    self.dmg_win = Some(DmgWin {
                        u: i,
                        hp: (hp0, un.hp),
                        mp: (mp0, un.mp),
                        ex: (ex0, ex1),
                        wex: (wex0, wex1),
                        aex: (aex0, aex1),
                        t: 0,
                        slow: true,
                        note: None,
                        after_bean: None,
                    });
                    self.turn_hold = if self.cheat { 6 } else if side == Side::Enemy { 36 } else { 54 };
                    return true;
                }
            }
        }
        false
    }

    /// 지형 표 행 = 병종 (원작 FUN_00407bc0)
    fn group(&self, u: usize) -> usize {
        Self::move_row(self.units[u].job)
    }

    /// 물리 피해 (원작 FUN_0043dd5b). counter = 반격 (×3/4)
    fn damage(&mut self, a: usize, d: usize, counter: bool) -> i32 {
        let dmg = self.damage_base(a, d, (self.units[a].x, self.units[a].y), counter);
        let r = self.rand(7) as u32;
        let mut dmg = if r < 3 { dmg.saturating_sub(r).max(1) } else { dmg - 2 + r };
        if self.cheat {
            dmg = if self.units[a].side == Side::Enemy { 1 } else { dmg * 4 };
        }
        (dmg as i32).min(self.units[d].hp.max(0))
    }

    /// 물리 피해, 난수 빼고 (원작 FUN_0043dd5b(…, 난수 0) — AI 평가도 이것). apos = 공격자가 서는 칸 (지형)
    fn damage_base(&self, a: usize, d: usize, apos: (i32, i32), counter: bool) -> u32 {
        let ea = self.terrain_bonus(self.units[a].job, apos.0, apos.1) as u32 / 10;
        let ed = self.terrain_bonus(self.units[d].job, self.units[d].x, self.units[d].y) as u32 / 10;
        let atk = self.val(a, 0) * ea / 10;
        let def = self.val(d, 1) * ed / 10;
        let mut dmg = self.units[a].level.max(1) as u32 + 25;
        if atk < def {
            dmg = dmg.saturating_sub((def - atk) >> 1).max(1);
        } else {
            dmg += (atk - def) >> 1;
        }
        let (ga, gd) = (self.group(a), self.group(d));
        match ga {
            1 => {
                if gd == 3 {
                    dmg = (dmg * 3 / 5).max(1);
                } else if gd == 2 || gd == 5 {
                    dmg = dmg * 3 >> 1;
                }
            }
            2 | 4 | 5 => {
                if gd == 3 || gd == 0x11 || gd == 0x10 {
                    dmg = dmg * 3 >> 1;
                }
                // 기마갑옷('=') 은 특수치 % 만큼 줄임
                if let Some(v) = self.sp(d, 0x3D) {
                    dmg -= dmg * v as u32 / 100;
                }
            }
            _ => {}
        }
        // 청공검('-') 은 그룹 3 상대에게 특수치 % 더
        if gd == 3 {
            if let Some(v) = self.sp(a, 0x2D) {
                dmg += dmg * v as u32 / 100;
            }
        }
        if counter {
            dmg = (dmg * 3 >> 2).max(1);
        }
        dmg
    }

    /// 비율 곡선 (원작 FUN_00406046 / FUN_004060c9): a ≥ 3d 100, ≥ 2d 20+80(a−2d)/d, ≥ d 2+18(a−d)/d, 그 외 1
    fn ratio_curve(a: u32, d: u32) -> u32 {
        let d = d.max(1);
        if a >= d * 3 {
            100
        } else if a >= d * 2 {
            (a - d * 2) * 80 / d + 20
        } else if a >= d {
            (a - d) * 18 / d + 2
        } else {
            1
        }
    }

    /// 명중률 (원작 FUN_0043d61d, 순발력 비교)
    fn hit_rate_st(&self, a: usize, d: usize, d_status: u8) -> u32 {
        // 거울갑옷('8') 은 원거리(그룹 2·4·5) 공격을 안 맞음 (혼란해도), 그다음 혼란한 상대는 반드시 맞음
        if self.sp(d, 0x38).is_some() && matches!(self.group(a), 2 | 4 | 5) {
            return 0;
        }
        if d_status & status::CONFUSE != 0 {
            return 100;
        }
        let mut r = self.hit_rate_base(a, d);
        if let Some(v) = self.sp(a, 0x27) {
            r = (r + v as u32).min(100);
        }
        for code in [0x35, 0x37] {
            if let Some(v) = self.sp(d, code) {
                r = r.saturating_sub(v as u32);
            }
        }
        r
    }

    fn hit_rate_base(&self, a: usize, d: usize) -> u32 {
        let (x, y) = (self.val(a, 3), self.val(d, 3).max(1));
        if x >= y * 2 {
            100
        } else if x >= y {
            (x - y) * 10 / y + 90
        } else if x >= y / 2 {
            (x - y / 2) * 30 / (y / 2).max(1) + 60
        } else {
            x.saturating_sub(y / 3) * 30 / (y / 3).max(1) + 30
        }
    }

    /// 공격 한 번 결과 (명중, 치명타 ×1.5, 연속 공격, 범위 공격, 반격 — 원작 FUN_00406851 / FUN_00406163 / FUN_00405be9 / FUN_004066fa)
    fn resolve(&mut self, a: usize, d: usize) {
        self.last_actor = Some(a);
        self.strikes.clear();
        let mut hp: std::collections::HashMap<usize, i32> = self.units.iter().enumerate().map(|(i, u)| (i, u.hp)).collect();
        let mut mp: std::collections::HashMap<usize, i32> = self.units.iter().enumerate().map(|(i, u)| (i, u.mp)).collect();
        let mut st_map: std::collections::HashMap<usize, u8> = self.units.iter().enumerate().map(|(i, u)| (i, u.status)).collect();
        let mut beans_left = self.inventory.iter().filter(|it| it.0 == 87).count();
        let roll_status = |b: &mut Self, x: usize| -> u8 {
            let mut bits = 0u8;
            for (code, bit) in [(0x23u8, status::CONFUSE), (0x24, status::POISON), (0x25, status::PARALYZE), (0x26, status::SEAL)] {
                if b.sp(x, code).is_some() {
                    bits |= bit;
                }
            }
            let job_bit = match b.units[x].job {
                0x32 => Some(status::CONFUSE),
                0x31 => Some(status::POISON),
                0x2A => Some(status::PARALYZE),
                _ => None,
            };
            if let Some(bit) = job_bit {
                if b.rand(100) < 60 {
                    bits |= bit;
                }
            }
            bits
        };
        let strike_one = |b: &mut Self,
                          x: usize,
                          y: usize,
                          counter: bool,
                          crit_ok: bool,
                          second: bool,
                          hp: &mut std::collections::HashMap<usize, i32>,
                          mp: &mut std::collections::HashMap<usize, i32>,
                          st_map: &mut std::collections::HashMap<usize, u8>,
                          beans_left: &mut usize|
         -> (StrikeHit, bool) {
            let cur_st = st_map.get(&y).copied().unwrap_or(0);
            let hit = (b.rand(100) as u32) < b.hit_rate_st(x, y, cur_st) || b.cheat && b.units[x].side != Side::Enemy;
            // 원작 FUN_00406163: 명중 여부와 무관하게 주 대상이 살아 있으면 회심 판정 먼저 수행 (옥새 ')' 는 빗나가도 100% 회심 기 모으기 연출·막기 소리 SE31)
            let rate = if b.sp(x, 0x29).is_some() { 100 } else { Self::ratio_curve(b.val(x, 4), b.val(y, 4)) };
            let crit = crit_ok && *hp.get(&y).unwrap_or(&0) > 0 && (b.rand(100) as u32) < rate;
            if !hit {
                return (StrikeHit { target: y, dmg: None, mp_dmg: false, set_status: 0 }, crit);
            }
            let mut dmg = b.damage(x, y, counter);
            if crit {
                // 황금갑옷('9') 은 치명타를 막음
                dmg = if b.sp(y, 0x39).is_some() { 0 } else { dmg * 3 / 2 };
            }
            // 연환갑옷(':') 은 연속 공격을 막음
            if second && b.sp(y, 0x3A).is_some() {
                dmg = 0;
            }
            // 용린갑옷('<') 은 MP 가 남아 있을 때 MP 로 받음 (원작 FUN_00406163: 남은 MP 만큼 상한)
            let m = mp.get(&y).copied().unwrap_or(0);
            if b.sp(y, 0x3C).is_some() && m > 0 {
                let md = dmg.min(m).max(0);
                mp.insert(y, m - md);
                // 원작 FUN_00405be9: 실제 피해(HP 또는 MP)가 들어가고 대상이 살아 있을 때만 무기·병과 상태이상 발동
                let set_status = if md > 0 && *hp.get(&y).unwrap_or(&0) > 0 { roll_status(b, x) } else { 0 };
                if set_status != 0 {
                    *st_map.entry(y).or_insert(0) |= set_status;
                }
                return (StrikeHit { target: y, dmg: Some(md), mp_dmg: true, set_status }, crit);
            }
            let h = hp.entry(y).or_insert(0);
            let dmg = dmg.min(*h).max(0);
            *h -= dmg;
            let alive = *h > 0;
            // 콩주머니('>'): HP 피해를 받고 살아 있으면 다음 타격·반격 전에 회복의 콩(+30) 자동 반영 (원작 FUN_00406851 → FUN_00405be9)
            if dmg > 0 && alive && b.sp(y, 0x3E).is_some() && *h < b.units[y].max_hp {
                let free = b.units[y].side != Side::Player;
                if free || *beans_left > 0 {
                    if !free {
                        *beans_left -= 1;
                    }
                    *h = (*h + 30).min(b.units[y].max_hp);
                }
            }
            let set_status = if dmg > 0 && alive { roll_status(b, x) } else { 0 };
            if set_status != 0 {
                *st_map.entry(y).or_insert(0) |= set_status;
            }
            (StrikeHit { target: y, dmg: Some(dmg), mp_dmg: false, set_status }, crit)
        };
        // 원작 FUN_00406851: 일제 타격마다 공격자는 한 번만 휘두르고 (FUN_00405aa4), 주 대상 + 범위 무기·병과(사모·중포차·벽력차·맹호대)
        // 주변 대상들을 한 묶음(Strike)으로 처리. 타격 직후 상태이상(유성추 혼란 등)이 즉시 반영되어 2타 명중률 및 반격 불가 판정에 적용됨
        let volley = |b: &mut Self,
                      x: usize,
                      y: usize,
                      counter: bool,
                      second: bool,
                      hp: &mut std::collections::HashMap<usize, i32>,
                      mp: &mut std::collections::HashMap<usize, i32>,
                      st_map: &mut std::collections::HashMap<usize, u8>,
                      beans_left: &mut usize| {
            let (xx, xy, yx, yy) = (b.units[x].x, b.units[x].y, b.units[y].x, b.units[y].y);
            let kind = b.splash_kind(x);
            let side = b.units[x].side;
            let mut ts = vec![y];
            if kind != 0 {
                for c in Self::area_cells(kind, (yx, yy), ((yx - xx).signum(), (yy - xy).signum())).into_iter().skip(1) {
                    if let Some(t) = b.at(c.0, c.1).filter(|&t| t != y && b.units[t].side.hostile(side) && hp[&t] > 0) {
                        ts.push(t);
                    }
                }
            }
            let mut targets = Vec::with_capacity(ts.len());
            let mut crit0 = false;
            for (k, t) in ts.into_iter().enumerate() {
                let (hit, crit) = strike_one(b, x, t, counter, k == 0, second, hp, mp, st_map, beans_left);
                if k == 0 {
                    crit0 = crit;
                }
                targets.push(hit);
            }
            if !targets.is_empty() {
                b.strikes.push_back(Strike { attacker: x, targets, crit: crit0 });
            }
        };
        volley(self, a, d, false, false, &mut hp, &mut mp, &mut st_map, &mut beans_left);
        if hp[&d] > 0 && (self.rand(100) as u32) < Self::ratio_curve(self.val(a, 3), self.val(d, 3)) {
            volley(self, a, d, false, true, &mut hp, &mut mp, &mut st_map, &mut beans_left);
        }
        // 반격 (원작 FUN_004066fa): 맞은 쪽 x 가 친 쪽 y 에게 — 둘 다 살아 있고, x 가 혼란이 아니고(이번 공격에 유성추·인형으로 걸린 혼란 포함),
        // y 가 청룡언월도(',') 가 아니고, 사거리 안. 자웅일대검·쌍편('(')은 반격을 받았을 때 다시 반격
        let (ax, ay, dx, dy) = (self.units[a].x, self.units[a].y, self.units[d].x, self.units[d].y);
        let can_counter = |b: &Self,
                           x: usize,
                           y: usize,
                           (xx, xy): (i32, i32),
                           (yx, yy): (i32, i32),
                           hp: &std::collections::HashMap<usize, i32>,
                           st_map: &std::collections::HashMap<usize, u8>| {
            hp[&x] > 0
                && hp[&y] > 0
                && st_map.get(&x).copied().unwrap_or(0) & status::CONFUSE == 0
                && b.sp(y, 0x2C).is_none()
                && b.in_range(x, (xx, xy), (yx, yy))
        };
        if can_counter(self, d, a, (dx, dy), (ax, ay), &hp, &st_map) {
            volley(self, d, a, true, false, &mut hp, &mut mp, &mut st_map, &mut beans_left);
            if self.sp(a, 0x28).is_some() && can_counter(self, a, d, (ax, ay), (dx, dy), &hp, &st_map) {
                volley(self, a, d, true, false, &mut hp, &mut mp, &mut st_map, &mut beans_left);
            }
        }
    }

    /// 콩주머니 ('>', 원작 FUN_00405be9 물리 / FUN_00424b40 책략 → FUN_004201f7 → FUN_0041f22f → FUN_0041ecb2):
    /// HP 피해를 받고 살아 있으면 회복의 콩 (0x57=87, +30) 을 자동으로 사용 (조조군은 소지품에 있을 때만 1개 소모, 적·우군은 무제한)
    fn trigger_bean(&mut self, y: usize) -> Option<(usize, i32, i32)> {
        if self.units[y].hp > 0 && self.sp(y, 0x3E).is_some() && self.units[y].hp < self.units[y].max_hp {
            let free = self.units[y].side != Side::Player;
            let have = self.inventory.iter().position(|it| it.0 == 87);
            if free || have.is_some() {
                if let (false, Some(k)) = (free, have) {
                    self.inventory.remove(k);
                }
                let hp0 = self.units[y].hp;
                let hp1 = (hp0 + 30).min(self.units[y].max_hp);
                self.units[y].hp = hp1;
                self.cast_log.push(format!("@콩주머니 {} {hp0}→{hp1}", self.units[y].person));
                return Some((y, hp0, hp1));
            }
        }
        None
    }

    /// 콩주머니 자동 사용 연출 진행 (원작 FUN_0041ecb2 아이템 들기·SE41·스며듦 + FUN_00452964 회복 창). 진행 중이면 true
    fn step_bean_anim(&mut self) -> bool {
        if self.bean_anim.is_none() {
            let Some((u, hp0, hp1)) = self.bean_queue.pop_front() else { return false };
            if !self.units.get(u).is_some_and(|un| un.visible && un.hp > 0) {
                return !self.bean_queue.is_empty();
            }
            let (x, y) = (self.units[u].x, self.units[u].y);
            self.cursor = (x, y);
            if x * CELL < self.cam.0 + 48 || x * CELL > self.cam.0 + 544 || y * CELL < self.cam.1 + TOP_BAR + 24 || y * CELL > self.cam.1 + 384 {
                self.focus(x, y);
            }
            if self.cheat {
                return !self.bean_queue.is_empty();
            }
            self.units[u].dir = 0;
            self.units[u].pose = Some(6);
            self.bean_anim = Some((u, hp0, hp1, 0));
        }
        let (u, hp0, hp1, t) = self.bean_anim.unwrap();
        if t == 8 {
            self.sounds.push("SE41.WAV".into());
            self.units[u].pose = None;
            self.units[u].motion = Some((1, self.anim_tick));
        }
        if t == 23 {
            self.units[u].motion = None;
        }
        if t == 47 {
            let mp = self.units[u].mp;
            let ex = self.units[u].off.exp.min(100) as i32;
            let mut w = self.make_dmg_win(u, (hp0, hp1), (mp, mp), (ex, ex));
            w.slow = true;
            self.dmg_win = Some(w);
        }
        if t >= 47 + 40 {
            self.dmg_win = None;
            self.units[u].pose = None;
            self.units[u].motion = None;
            self.bean_anim = None;
            return !self.bean_queue.is_empty();
        }
        self.bean_anim = Some((u, hp0, hp1, t + 1));
        true
    }

    /// 경험치 (원작 FUN_00403afb): 격파 32+8×레벨차(최대 200) / 아니면 8+2×레벨차(최대 100)
    fn exp_for(la: i32, lt: i32, killed: bool) -> u32 {
        let (la, lt) = (la.max(1) as u32, lt.max(1) as u32);
        if killed {
            if la < lt { ((lt - la) * 8 + 32).min(200) } else { 32u32.saturating_sub((la - lt) * 4).max(10) }
        } else if la < lt {
            ((lt - la) * 2 + 8).min(100)
        } else {
            8u32.saturating_sub(la - lt).max(1)
        }
    }

    pub fn alive(&self, side: Side) -> impl Iterator<Item = usize> + '_ {
        self.units.iter().enumerate().filter(move |(_, u)| u.visible && u.hp > 0 && u.side == side).map(|(i, _)| i)
    }

    pub fn focus(&mut self, x: i32, y: i32) {
        let (mw, mh) = (self.cols * CELL, self.rows * CELL);
        self.cam.0 = (x * CELL + 24 - 320).clamp(0, (mw - 640).max(0));
        self.cam.1 = (y * CELL + 24 - 240).clamp(-TOP_BAR, (mh - 480).max(-TOP_BAR));
    }

    /// 걷기 진행. 모두 섰으면 true
    /// 떠나는 연출 시작 (원작 FUN_004438a5 → FUN_00443b0b). 반환: 걸리는 틱
    /// 0 퇴각: SE16, 3단위씩 두 번 깜빡이고 사라짐 (12) / 1 퇴장: SE06, 4단위 뒤 SE17 과 함께 4px 씩 가라앉음 (16) /
    /// 2 사망: 무릎 꿇고 3단위씩 4번·1단위씩 6번 깜빡임 (36) → SE22, 하얘짐 16 → 바탕으로 사라짐 16 (68). 단위 = 원작 1/20 초
    pub fn start_leave(&mut self, u: usize, kind: u8) -> u32 {
        if !self.units[u].visible {
            return 0;
        }
        self.units[u].leave = Some((kind, 0));
        if kind == 0 {
            self.sounds.push("SE16.WAV".into());
        } else if kind == 1 {
            self.sounds.push("SE06.WAV".into());
        }
        // 마지막 장이 사라지는 틱까지 기다림
        leave_units(kind) * 3 / 2 + 1
    }

    /// 걷는 소리 (원작 FUN_004414fb): 도착 칸 지형 2 → 27, 7 → 26, 9·13 → 29, 10 → 28,
    /// 그 외 병종 그룹 0·3·4·11·13 → 24, 5·21·22 → 25, 20 → 없음, 나머지 23
    fn step_sound(&self, u: usize) -> Option<u8> {
        let un = &self.units[u];
        match self.terr(un.x, un.y) {
            2 => Some(27),
            7 => Some(26),
            9 | 13 => Some(29),
            10 => Some(28),
            _ => match self.group(u) {
                0 | 3 | 4 | 11 | 13 => Some(24),
                5 | 21 | 22 => Some(25),
                20 => None,
                _ => Some(23),
            },
        }
    }

    pub fn animate(&mut self) -> bool {
        let mut idle = true;
        let mut stepped = Vec::new();
        let mut cam_step: Option<((i32, i32), (i32, i32))> = None;
        for (i, u) in self.units.iter_mut().enumerate() {
            if let Some(&(nx, ny)) = u.path.front() {
                idle = false;
                if u.visible && (u.px - (u.x * CELL) as f32).abs() < 0.1 && (u.py - (u.y * CELL) as f32).abs() < 0.1 && cam_step.is_none() {
                    cam_step = Some(((u.x, u.y), (nx, ny)));
                }
                let (tx, ty) = ((nx * CELL) as f32, (ny * CELL) as f32);
                let (dx, dy) = (tx - u.px, ty - u.py);
                u.dir = if dx.abs() > dy.abs() { if dx < 0.0 { 2 } else { 3 } } else if dy < 0.0 { 1 } else { 0 };
                // 원작 FUN_00444170 (보통 속도): 1단위에 12px, 말 탄 병과 (FUN_004420cf: 0·3·4·11·13·17·20) 는 24px → 30틱 기준 8 / 16
                let fast = matches!(Self::move_row(u.job), 0 | 3 | 4 | 11 | 13 | 17 | 20);
                let sp = if fast { 16.0 } else { 8.0 };
                if dx.abs() <= sp && dy.abs() <= sp {
                    u.px = tx;
                    u.py = ty;
                    u.x = nx;
                    u.y = ny;
                    u.path.pop_front();
                    if u.path.is_empty() {
                        if let Some(d) = u.end_dir.take() {
                            u.dir = d;
                        }
                    }
                    if u.visible {
                        stepped.push(i);
                    }
                } else {
                    u.px += dx.signum() * sp.min(dx.abs());
                    u.py += dy.signum() * sp.min(dy.abs());
                }
            }
        }
        // 원작 FUN_00444170: 부대가 화면 가장자리 1칸 안쪽으로 걸어 들어가면 한 칸씩 화면도 함께 밀어 따라감
        if let Some(((ox, oy), (nx, ny))) = cam_step {
            let (mw, mh) = (self.cols * CELL, self.rows * CELL);
            if nx * CELL < self.cam.0 || nx * CELL + CELL > self.cam.0 + 640 || ny * CELL < self.cam.1 + TOP_BAR || ny * CELL + CELL > self.cam.1 + 480 {
                self.focus(nx, ny);
            } else {
                if ny < oy && ny > 0 && (ny - 1) * CELL < self.cam.1 + TOP_BAR {
                    self.cam.1 = (self.cam.1 - CELL).max(-TOP_BAR);
                } else if ny > oy && ny + 1 < self.rows && (ny + 2) * CELL > self.cam.1 + 480 {
                    self.cam.1 = (self.cam.1 + CELL).min((mh - 480).max(-TOP_BAR));
                }
                if nx < ox && nx > 0 && (nx - 1) * CELL < self.cam.0 {
                    self.cam.0 = (self.cam.0 - CELL).max(0);
                } else if nx > ox && nx + 1 < self.cols && (nx + 2) * CELL > self.cam.0 + 640 {
                    self.cam.0 = (self.cam.0 + CELL).min((mw - 640).max(0));
                }
            }
        }
        if let Some(w) = self.dmg_win.as_mut() {
            w.t += 1;
        }
        self.anim_tick = self.anim_tick.wrapping_add(1);
        if let Some(l) = self.lvup.as_mut() {
            l.t += 1;
        }
        let mut se = Vec::new();
        for un in &mut self.units {
            // 움직이거나 공격·피격 자세가 되면 다시 그려짐 → 동작 자세 풀림
            if un.motion.is_some() && (!un.path.is_empty() || un.pose.is_some()) {
                un.motion = None;
            }
            if let Some(t) = un.appear {
                un.appear = if t >= 18 { None } else { Some(t + 1) };
            }
            if let Some((k, t)) = un.leave {
                let end = leave_units(k) * 3 / 2;
                if k == 1 && t == 6 {
                    se.push("SE17.WAV");
                }
                if k == 2 && t == 54 {
                    se.push("SE22.WAV");
                }
                if t >= end {
                    un.leave = None;
                    un.visible = false;
                    un.gone = true;
                } else {
                    un.leave = Some((k, t + 1));
                }
            }
        }
        for x in se {
            self.sounds.push(x.into());
        }
        for i in stepped {
            if let Some(n) = self.step_sound(i) {
                self.sounds.push(format!("SE{n:02}.WAV"));
            }
        }
        if let Some((_, t)) = &mut self.message {
            *t = t.saturating_sub(1);
            if *t == 0 {
                self.message = None;
            }
        }
        if let Some(p) = &mut self.popup {
            p.3 = p.3.saturating_sub(1);
            if p.3 == 0 {
                self.popup = None;
            }
        }
        idle
    }

    pub fn walk_to(&mut self, ui: usize, x: i32, y: i32, end_dir: Option<u8>) {
        // 도착 칸에 다른 부대가 있으면 가장 가까운 빈 칸으로 (원작 FUN_0045b467 → FUN_004411b0)
        let (x, y) = if (self.units[ui].x, self.units[ui].y) == (x, y) { (x, y) } else { self.free_cell(ui, x, y) };
        let p = self.route(ui, (x, y), true);
        if p.is_empty() {
            if let Some(d) = end_dir {
                self.units[ui].dir = d;
            }
            self.units[ui].end_dir = None;
        } else {
            self.units[ui].end_dir = end_dir;
        }
        self.units[ui].path = p;
    }

    fn cell_at_screen(&self, mx: i32, my: i32) -> (i32, i32) {
        ((mx.clamp(0, 639) + self.cam.0).div_euclid(CELL), (my.clamp(0, 479) + self.cam.1).div_euclid(CELL))
    }

    /// 사람 차례 입력/진행. 반환: 사건 검사가 필요하면 true
    /// 전체 지도 위치 (오른쪽 위 — 명령창·책략/도구창·메뉴 중이거나 선택 가능한 칸을 가릴 때는 잠시 숨김)
    fn minimap_rect(&self) -> Option<(i32, i32, i32, i32)> {
        let m = self.minimap.as_ref().filter(|_| self.show_minimap)?;
        if matches!(self.phase, Phase::Menu { .. } | Phase::StratList { .. } | Phase::ToolList { .. } | Phase::Sys { .. }) {
            return None;
        }
        let (mx, my, mw, mh) = (640 - m.w as i32 - 8, 30, m.w as i32, m.h as i32);
        if let Phase::Selected { cells, .. }
        | Phase::Targeting { cells, .. }
        | Phase::StratTarget { cells, .. }
        | Phase::ToolTarget { cells, .. } = &self.phase
        {
            let overlaps = |(gx, gy): (i32, i32)| {
                let (tx, ty) = (gx * CELL - self.cam.0, gy * CELL - self.cam.1);
                tx + CELL > mx - 4 && tx < mx + mw + 4 && ty + CELL > my - 4 && ty < my + mh + 4
            };
            if cells.iter().copied().any(overlaps) {
                return None;
            }
            if let (Phase::StratTarget { unit, sid, .. }, Some(aim)) = (&self.phase, self.strat_aim) {
                if self.strat_area_cells(*unit, *sid, aim).into_iter().any(overlaps) {
                    return None;
                }
            }
        }
        Some((mx, my, mw, mh))
    }

    /// 끌어서 화면 옮기기 (어느 단계에서나). 반환: 끌지 않고 뗀 칸 (탭)
    pub fn drag_input(&mut self, inp: &Input) -> Option<(i32, i32)> {
        // 책략·도구 목록이 열려 있을 때는 목록 자체 드래그 스크롤과 부딪히지 않게 전장 카메라 이동을 멈춤
        if matches!(self.phase, Phase::StratList { .. } | Phase::ToolList { .. }) {
            self.drag = None;
            return None;
        }
        let modal_sys = matches!(self.phase, Phase::Sys { .. });
        let menu_rect = if let Phase::Menu { unit, .. } = self.phase {
            let (bx, by) = self.menu_pos(unit);
            Some((bx, by, 120, self.menu_items(unit).len() as i32 * 30 + 4))
        } else {
            None
        };
        // 전체 지도를 누르면 그곳으로
        if !modal_sys {
            if let (Some((mx, my)), Some((x, y, w, h))) = (inp.mouse, self.minimap_rect()) {
                if mx >= x && my >= y && mx < x + w && my < y + h {
                    if inp.held & key::DECIDE != 0 {
                        let (cx, cy) = ((mx - x) / 6, (my - y) / 6);
                        self.focus(cx, cy);
                    }
                    self.drag = None;
                    return None;
                }
            }
        }
        let mut tapped = None;
        if let Some((mx, my)) = inp.mouse {
            if inp.held & key::DECIDE != 0 {
                match &mut self.drag {
                    None => self.drag = Some((mx, my, self.cam.0, self.cam.1, false)),
                    Some((sx, sy, cx, cy, moved)) => {
                        let in_menu = menu_rect.is_some_and(|(bx, by, bw, bh)| *sx >= bx && *sx < bx + bw && *sy >= by && *sy < by + bh);
                        if !in_menu && (mx - *sx).abs() + (my - *sy).abs() > 12 {
                            *moved = true;
                        }
                        if *moved && !modal_sys {
                            let (mw, mh) = (self.cols * CELL, self.rows * CELL);
                            let (min_y, max_y) = if !self.deploy_slots.is_empty() {
                                (-TOP_BAR - 24, (mh - 376).max(-TOP_BAR))
                            } else {
                                (-TOP_BAR, (mh - 480).max(-TOP_BAR))
                            };
                            self.cam.0 = (*cx - (mx - *sx)).clamp(0, (mw - 640).max(0));
                            self.cam.1 = (*cy - (my - *sy)).clamp(min_y, max_y);
                        }
                    }
                }
            } else if let Some((_, _, _, _, moved)) = self.drag.take() {
                if !moved {
                    tapped = Some(self.cell_at_screen(mx, my));
                }
            }
        }
        tapped
    }

    pub fn update_player(&mut self, inp: &Input) -> bool {
        // 혼란한 조조군 부대는 조작 불가 (원작 FUN_00450130)
        for i in self.alive(Side::Player).collect::<Vec<_>>() {
            if self.units[i].status & status::CONFUSE != 0 {
                self.units[i].acted = true;
            }
        }
        // 조작할 조조군 부대가 없으면 (첫 전투 1턴처럼 아직 도착 전) 차례를 자동으로 넘김
        if matches!(self.phase, Phase::PlayerIdle) && !self.alive(Side::Player).any(|i| !self.units[i].acted) {
            self.end_player_turn();
            return true;
        }
        // 정보 창을 닫은 누름은 손을 뗄 때까지 무시
        if self.suppress_tap {
            self.drag = None;
            if inp.held & key::DECIDE != 0 || inp.click {
                return false;
            }
            self.suppress_tap = false;
        }
        let mut tapped = self.drag_input(inp);
        self.hover_cell = if inp.hover { inp.mouse.map(|(mx, my)| self.cell_at_screen(mx, my)) } else { None };
        let modal_list = matches!(self.phase, Phase::StratList { .. } | Phase::ToolList { .. } | Phase::Sys { .. });
        // 키보드 (목록 창이 열려 있을 때는 방향키·휠이 전장 커서를 움직이지 않게 함)
        let mut dc = (0, 0);
        if !modal_list {
            if inp.pressed & key::UP != 0 { dc.1 -= 1; }
            if inp.pressed & key::DOWN != 0 { dc.1 += 1; }
            if inp.pressed & key::LEFT != 0 { dc.0 -= 1; }
            if inp.pressed & key::RIGHT != 0 { dc.0 += 1; }
        }
        if dc != (0, 0) {
            self.cursor = ((self.cursor.0 + dc.0).clamp(0, self.cols - 1), (self.cursor.1 + dc.1).clamp(0, self.rows - 1));
            let c = self.cursor;
            if c.0 * CELL < self.cam.0 + 48 || c.0 * CELL > self.cam.0 + 560 || c.1 * CELL < self.cam.1 + 48 || c.1 * CELL > self.cam.1 + 400 {
                self.focus(c.0, c.1);
            }
        }
        if !modal_list && inp.mouse.is_none() && inp.pressed & key::DECIDE != 0 {
            tapped = Some(self.cursor);
        }
        let cancel = inp.pressed & key::CANCEL != 0;
        if let Some(c) = tapped {
            self.cursor = c;
        }
        // 길게 누르기·오른쪽 클릭: 그 부대의 장수 정보 (배치 단계에서는 원군·복병 부대도 확인 가능)
        if inp.alt && matches!(self.phase, Phase::Deploy | Phase::PlayerIdle | Phase::Selected { .. } | Phase::Peek { .. }) {
            if let Some(u) = inp.mouse.and_then(|(mx, my)| {
                let c = self.cell_at_screen(mx, my);
                self.deploy_unit_at(c).or_else(|| self.at(c.0, c.1))
            }) {
                self.phase = self.idle_phase();
                self.open_info = Some(u);
                self.suppress_tap = true;
                self.drag = None;
                return false;
            }
        }
        // 위쪽 띠 [메뉴] (원작 메뉴 막대) = 웹 오른쪽 메뉴 버튼: 부대를 고른 중·범위 보기 중·배치 중이어도 바로 메뉴
        if matches!(self.phase, Phase::Deploy | Phase::PlayerIdle | Phase::Selected { .. } | Phase::Peek { .. }) {
            let menu_tap = tapped.is_some() && inp.mouse.is_some_and(|(mx, my)| my < 26 && mx >= 560);
            if menu_tap || std::mem::take(&mut self.open_menu) {
                self.phase = self.sys_menu();
                return false;
            }
        }
        match self.phase.clone() {
            Phase::Deploy => {
                self.deploy_hover_btn = None;
                if inp.hover && inp.held & key::DECIDE == 0 {
                    if let Some((mx, my)) = inp.mouse {
                        self.deploy_hover_btn = Self::deploy_btn_at(mx, my);
                        if self.deploy_hover_btn.is_none() && !(mx >= 408 && my >= 384) {
                            let c = self.cell_at_screen(mx, my);
                            if let Some(u) = self.deploy_unit_at(c).or_else(|| self.at(c.0, c.1)) {
                                self.info_unit = Some((u, 45));
                            }
                        }
                    }
                }
                if cancel {
                    if self.deploy_sel.take().is_some() {
                        self.sounds.push("SE01.WAV".into());
                    } else if inp.mouse.is_none() {
                        // 키보드 전용 조작: 아무것도 선택하지 않은 상태에서 취소 키를 누르면 배치 명령 창 표시
                        self.phase = self.sys_deploy_menu();
                    }
                    return false;
                }
                if let Some(c) = tapped {
                    if let Some((mx, my)) = inp.mouse {
                        if let Some(btn) = Self::deploy_btn_at(mx, my) {
                            match btn {
                                0 => self.reset_deploy_default(),
                                1 => self.randomize_deploy(),
                                2 => self.cycle_deploy_focus(),
                                _ => self.finish_deploy(),
                            }
                            return false;
                        }
                        if mx >= 408 && my >= 384 {
                            return false;
                        }
                        let box_u = self
                            .deploy_sel
                            .and_then(|i| self.deploy_slots.get(i))
                            .and_then(|s| s.cur_person)
                            .and_then(|p| self.unit_of(p))
                            .or_else(|| self.info_unit.map(|x| x.0));
                        if let Some((ubx, uby)) = box_u.and_then(|u| self.unit_box_pos(u)) {
                            if mx >= ubx && mx < ubx + 404 && my >= uby && my < uby + 96 {
                                return false;
                            }
                        }
                    }
                    if let Some(idx) = self.deploy_slots.iter().position(|s| s.x == c.0 && s.y == c.1) {
                        if let Some(pid) = self.deploy_slots[idx].cur_person {
                            if let Some(u) = self.unit_of(pid) {
                                self.info_unit = Some((u, 180));
                            }
                        }
                        if self.deploy_slots[idx].fixed {
                            self.sounds.push("SE01.WAV".into());
                            self.message = Some(("조조 및 필수 출진 장수는 자리가 고정되어 있습니다".into(), 50));
                        } else {
                            match self.deploy_sel {
                                None => {
                                    if self.deploy_slots[idx].cur_person.is_some() {
                                        self.deploy_sel = Some(idx);
                                        self.sounds.push("SE02.WAV".into());
                                    } else {
                                        self.message = Some(("먼저 옮길 장수를 선택하세요".into(), 40));
                                    }
                                }
                                Some(prev) if prev == idx => {
                                    self.deploy_sel = None;
                                    self.sounds.push("SE01.WAV".into());
                                }
                                Some(prev) => {
                                    self.try_swap_deploy(prev, idx);
                                }
                            }
                        }
                    } else if let Some(u) = self.at(c.0, c.1) {
                        self.info_unit = Some((u, 150));
                        if self.deploy_sel.is_some() {
                            self.message = Some(("파란색 배치 가능 자리를 선택하세요".into(), 40));
                        }
                    } else if self.deploy_sel.is_some() {
                        self.message = Some(("파란색 배치 가능 자리를 선택하세요".into(), 40));
                    } else if inp.mouse.is_none() {
                        self.phase = self.sys_deploy_menu();
                    }
                }
            }
            Phase::PlayerIdle => {
                if let Some(c) = tapped {
                    if let Some(u) = self.at(c.0, c.1) {
                        self.unit_tapped = true;
                        let cells = self.reachable(u);
                        if self.units[u].side == Side::Player && !self.units[u].acted {
                            self.phase = Phase::Selected { unit: u, cells };
                        } else {
                            self.phase = Phase::Peek { unit: u, cells };
                        }
                    }
                }
            }
            Phase::Sys { kind, mut list, units } => {
                let tap_any = tapped.is_some() || inp.pressed & key::DECIDE != 0;
                match list.update(inp, tap_any) {
                    super::ui::Pick::Cancel => {
                        self.phase = if kind == 0 || kind == 9 { self.idle_phase() } else { self.sys_menu() };
                    }
                    super::ui::Pick::Row(k) if kind == 9 => {
                        self.phase = Phase::Deploy;
                        match k {
                            0 => self.finish_deploy(),
                            1 => self.randomize_deploy(),
                            2 => self.reset_deploy_default(),
                            3 => self.cycle_deploy_focus(),
                            _ => {}
                        }
                    }
                    super::ui::Pick::Row(k) if kind == 0 => {
                        self.phase = match k {
                            0 => self.sys_units(),
                            1 => self.sys_items(),
                            2 => self.sys_terrain(),
                            3 => self.sys_victory(),
                            // 전투 보상 (리메이크 추가): 스크립트를 읽어야 하니 엔진이 창을 만듦 (reward.rs)
                            4 => {
                                self.want_rewards = true;
                                self.idle_phase()
                            }
                            5 if self.deploy_slots.is_empty() => {
                                // 미실행 부대 검색: 다음 행동 안 한 조조군 부대로
                                let list: Vec<usize> = self.alive(Side::Player).filter(|&i| !self.units[i].acted).collect();
                                let cur = self.at(self.cursor.0, self.cursor.1);
                                let next = list.iter().copied().find(|&i| Some(i) > cur).or(list.first().copied());
                                if let Some(i) = next {
                                    let (x, y) = (self.units[i].x, self.units[i].y);
                                    self.cursor = (x, y);
                                    self.focus(x, y);
                                    self.info_unit = Some((i, 90));
                                }
                                Phase::PlayerIdle
                            }
                            6 if self.deploy_slots.is_empty() => {
                                self.end_player_turn();
                                return true;
                            }
                            _ => self.idle_phase(),
                        };
                    }
                    super::ui::Pick::Row(k) if kind == 1 => {
                        // 장수 일람에서 고르면 그 부대로
                        if let Some(&i) = units.get(k) {
                            let (x, y) = (self.units[i].x, self.units[i].y);
                            self.cursor = (x, y);
                            if !self.deploy_slots.is_empty() {
                                self.focus_deploy(x, y);
                            } else {
                                self.focus(x, y);
                            }
                            self.info_unit = Some((i, 90));
                        }
                        self.phase = self.idle_phase();
                    }
                    super::ui::Pick::Row(k) if kind == 5 => {
                        // 전투 보상: 칸 조건이면 그 칸으로
                        match units.get(k) {
                            Some(&c) if c != usize::MAX => {
                                let (x, y) = ((c >> 8) as i32, (c & 0xFF) as i32);
                                self.cursor = (x, y);
                                if !self.deploy_slots.is_empty() {
                                    self.focus_deploy(x, y);
                                } else {
                                    self.focus(x, y);
                                }
                                self.phase = self.idle_phase();
                            }
                            _ => self.phase = Phase::Sys { kind, list, units },
                        }
                    }
                    _ => self.phase = Phase::Sys { kind, list, units },
                }
            }
            // 다음 누름(어디든)·취소에 닫음 (원작: 빈 칸이면 SE01, 아니면 SE02)
            Phase::Peek { .. } => {
                if cancel || tapped.is_some() {
                    self.sounds.push(if tapped.is_some_and(|c| self.at(c.0, c.1).is_some()) { "SE02.WAV" } else { "SE01.WAV" }.into());
                    self.phase = Phase::PlayerIdle;
                }
            }
            Phase::Selected { unit, cells } => {
                if cancel {
                    self.phase = Phase::PlayerIdle;
                } else if let Some(c) = tapped {
                    if cells.contains(&c) {
                        let from = (self.units[unit].x, self.units[unit].y);
                        let p = self.route(unit, c, false);
                        self.units[unit].path = p;
                        self.phase = Phase::Moving { unit, from };
                    } else {
                        self.phase = Phase::PlayerIdle;
                    }
                }
            }
            Phase::Moving { unit, from } => {
                if self.units[unit].path.is_empty() {
                    self.phase = Phase::Menu { unit, from };
                }
            }
            Phase::Menu { unit, from } => {
                let u = unit;
                let items = self.menu_items(u);
                if cancel {
                    let un = &mut self.units[u];
                    un.x = from.0;
                    un.y = from.1;
                    un.px = (from.0 * CELL) as f32;
                    un.py = (from.1 * CELL) as f32;
                    self.phase = Phase::PlayerIdle;
                } else if tapped.is_some() {
                    let pick = match inp.mouse {
                        Some((mx, my)) => {
                            let (bx, by) = self.menu_pos(u);
                            if mx >= bx && mx < bx + 120 && my >= by && my < by + items.len() as i32 * 30 + 4 {
                                Some(((my - by - 2).max(0) / 30) as usize)
                            } else {
                                None
                            }
                        }
                        None => items.iter().position(|s| s.1),
                    };
                    if let Some(k) = pick.filter(|&k| items.get(k).is_some_and(|s| s.1)) {
                        match items.get(k).map(|s| s.0) {
                            Some("취소") => {
                                let un = &mut self.units[u];
                                un.x = from.0;
                                un.y = from.1;
                                un.px = (from.0 * CELL) as f32;
                                un.py = (from.1 * CELL) as f32;
                                self.phase = Phase::PlayerIdle;
                            }
                            Some("공격") => {
                                let cells = self.attack_cells(u, (self.units[u].x, self.units[u].y));
                                self.phase = Phase::Targeting { unit: u, from, cells };
                            }
                            Some("책략") => {
                                let list = self.known_strategies(u);
                                self.list_top = 0;
                                self.list_sel = 0;
                                self.list_drag = None;
                                self.phase = Phase::StratList { unit: u, from, list };
                            }
                            Some("도구") => {
                                let list = self.tool_list();
                                self.list_top = 0;
                                self.list_sel = 0;
                                self.list_drag = None;
                                self.phase = Phase::ToolList { unit: u, from, list };
                            }
                            Some("대기") => {
                                self.units[u].acted = true;
                                self.phase = Phase::PlayerIdle;
                                self.after_player_action();
                                return true;
                            }
                            _ => {}
                        }
                    }
                }
            }
            Phase::StratList { unit, from, list } => {
                let tap_any = tapped.is_some() || inp.pressed & key::DECIDE != 0;
                match self.step_popup_list(list.len(), inp, tap_any, cancel) {
                    PopupPick::Close => self.phase = Phase::Menu { unit, from },
                    PopupPick::Row(k) => {
                        if let Some(&sid) = list.get(k) {
                            let need = self.strat_mp(unit, sid);
                            if let Some(why) = self.strat_block(unit, sid) {
                                // 원작 FUN_00422439 → FUN_00431c4c(2)
                                self.message = Some((why, 60));
                            } else if self.units[unit].mp >= need {
                                let cells = self.strat_cells(unit, sid);
                                self.strat_aim = None;
                                self.phase = Phase::StratTarget { unit, from, sid, cells };
                            } else {
                                self.message = Some(("MP가 모자랍니다".into(), 40));
                            }
                        }
                    }
                    PopupPick::None => {}
                }
            }
            Phase::ToolList { unit, from, list } => {
                let tap_any = tapped.is_some() || inp.pressed & key::DECIDE != 0;
                match self.step_popup_list(list.len(), inp, tap_any, cancel) {
                    PopupPick::Close => self.phase = Phase::Menu { unit, from },
                    PopupPick::Row(k) => {
                        if let Some(&inv) = list.get(k) {
                            let (x, y) = (self.units[unit].x, self.units[unit].y);
                            let cells: Vec<(i32, i32)> = [(0, 0), (0, -1), (0, 1), (-1, 0), (1, 0)].iter().map(|(dx, dy)| (x + dx, y + dy)).collect();
                            self.phase = Phase::ToolTarget { unit, from, inv, cells };
                        }
                    }
                    PopupPick::None => {}
                }
            }
            Phase::ToolTarget { unit, from, inv, cells } => {
                if cancel {
                    let list = self.tool_list();
                    self.clamp_popup_list(list.len());
                    self.phase = Phase::ToolList { unit, from, list };
                } else if let Some(c) = tapped {
                    match self.at(c.0, c.1).filter(|&t| cells.contains(&c) && !self.units[t].side.hostile(Side::Player) && self.tool_ok(inv, t)) {
                        Some(t) if self.tool_refusal(inv, t).is_some() => {
                            self.message = self.tool_refusal(inv, t).map(|m| (m, 60));
                        }
                        Some(t) => {
                            self.units[unit].dir = 0;
                            self.units[unit].pose = Some(6);
                            self.tool_pic = None;
                            self.phase = Phase::ToolUse { unit, target: t, inv, t: 0 };
                        }
                        None => self.message = Some(("대상이 없습니다".into(), 40)),
                    }
                }
            }
            Phase::StratTarget { unit, from, sid, cells } => {
                if cancel {
                    let list = self.known_strategies(unit);
                    self.clamp_popup_list(list.len());
                    self.phase = Phase::StratList { unit, from, list };
                } else if let Some(c) = tapped {
                    // 범위 책략은 먼저 누른 칸에 효과 범위를 보여 주고, 같은 칸을 다시 누르면 시전 (마우스는 올려 두면 보임)
                    // 원작 FUN_0045731d + FUN_00422aba: 주 대상 칸에는 반드시 대상 진영 부대가 있어야 함 (사거리 11 제외)
                    let wide = self.strat_area_cells(unit, sid, c).len() > 1;
                    if !cells.contains(&c) || !self.strat_can_aim(unit, sid, c) {
                        self.message = Some(("대상이 없습니다".into(), 40));
                        self.strat_aim = None;
                    } else if wide && self.strat_aim != Some(c) && !inp.hover {
                        self.strat_aim = Some(c);
                    } else {
                        self.strat_aim = None;
                        self.phase = Phase::Cast { unit, sid, cell: c, t: 0 };
                    }
                } else if inp.hover {
                    // 마우스: 대상이 될 수 있는 부대 위에 올렸을 때만 효과 범위 표시 (원작 FUN_00456189)
                    self.strat_aim = inp
                        .mouse
                        .map(|(mx, my)| self.cell_at_screen(mx, my))
                        .filter(|c| cells.contains(c) && self.strat_can_aim(unit, sid, *c));
                }
            }
            Phase::Cast { unit, sid, cell, t } => {
                if self.cast_step(unit, sid, cell, t) {
                    self.units[unit].acted = true;
                    self.phase = Phase::PlayerIdle;
                    self.after_player_action();
                    return true;
                }
                self.phase = Phase::Cast { unit, sid, cell, t: t + 1 };
            }
            Phase::Targeting { unit, from, cells } => {
                if cancel {
                    self.phase = Phase::Menu { unit, from };
                } else if let Some(c) = tapped {
                    if let Some(t) = self.at(c.0, c.1).filter(|&t| cells.contains(&c) && self.units[t].side.hostile(Side::Player)) {
                        self.phase = Phase::Attack { unit, target: t, t: 0 };
                    } else {
                        self.phase = Phase::Menu { unit, from };
                    }
                }
            }
            Phase::ToolUse { unit, target, inv, t } => {
                // 원작 단위 ×1.5: 들기 5 (8틱) → SE41, 머리 위 10 (15틱), 스며듦 16 (24틱)
                if t == 8 {
                    self.sounds.push("SE41.WAV".into());
                    self.units[unit].pose = None;
                    self.units[unit].motion = Some((1, self.anim_tick));
                }
                if t == 23 {
                    self.units[unit].motion = None;
                }
                if t == 47 && self.inventory.get(inv).is_some_and(|&(it, _)| self.items.get(it as usize * 25 + 17) == Some(&0x4C)) {
                    self.inventory.remove(inv);
                    self.tool_pic = None;
                    self.phase = Phase::Promote { unit, target, t: 0 };
                    return false;
                }
                if t == 47 {
                    let before = (self.units[target].hp, self.units[target].mp, self.units[target].off.exp.min(100) as i32, self.units[target].off.level);
                    let msg = self.use_tool(inv, target);
                    let un = &self.units[target];
                    let ex_to = if un.off.level > before.3 || un.off.exp == 0xFF { 100 } else { un.off.exp as i32 };
                    if (un.hp, un.mp, ex_to) != (before.0, before.1, before.2) {
                        self.dmg_win = Some(self.make_dmg_win(target, (before.0, un.hp), (before.1, un.mp), (before.2, ex_to)));
                    } else {
                        let (tx, ty) = (un.x, un.y);
                        self.popup = Some((tx * CELL + 4 - self.cam.0, ty * CELL - 8 - self.cam.1, msg, 30));
                    }
                }
                if t > 47 {
                    if self.fx_req.is_some() {
                        return false;
                    }
                    if let Some(mut f) = self.fx.take() {
                        if f.sound_now() {
                            self.sounds.push(format!("SE_M_{:02}.WAV", f.sound));
                        }
                        if !f.advance() {
                            self.fx = Some(f);
                            return false;
                        }
                    }
                }
                if t >= 47 + 40 {
                    self.dmg_win = None;
                    if self.run_levelup() {
                        return false;
                    }
                    self.tool_pic = None;
                    self.units[unit].acted = true;
                    self.phase = Phase::PlayerIdle;
                    self.after_player_action();
                    return true;
                }
                self.phase = Phase::ToolUse { unit, target, inv, t: t + 1 };
            }
            Phase::Promote { unit, target, t } => {
                if self.promote_step(target, t) {
                    self.units[unit].acted = true;
                    self.phase = Phase::PlayerIdle;
                    self.after_player_action();
                    return true;
                }
                // 새 병과 그림을 기다림
                if t != PROMO_SWAP || self.units[target].spc.is_some() {
                    self.phase = Phase::Promote { unit, target, t: t + 1 };
                }
            }
            Phase::Attack { unit, target, t } => {
                if self.attack_step(unit, target, t) {
                    self.units[unit].acted = true;
                    self.phase = Phase::PlayerIdle;
                    self.after_player_action();
                    return true;
                }
            }
            _ => {}
        }
        false
    }

    /// 쓸 수 있는 소모품 (소지품 번호, 같은 종류는 하나만)
    pub fn tool_list(&self) -> Vec<usize> {
        let mut seen = Vec::new();
        let mut out = Vec::new();
        for (i, &(it, _)) in self.inventory.iter().enumerate() {
            let t = self.items.get(it as usize * 25 + 17).copied().unwrap_or(0);
            if t >= 0x3F && !seen.contains(&it) {
                seen.push(it);
                out.push(i);
            }
        }
        out
    }

    /// 인수·경험의 열매를 쓸 수 없는 까닭 (원작 FUN_0041ea39 종류 0x4b·0x4c)
    fn tool_refusal(&self, inv: usize, t: usize) -> Option<String> {
        let &(it, _) = self.inventory.get(inv)?;
        let ty = self.items.get(it as usize * 25 + 17).copied()?;
        let o = &self.units[t].off;
        match ty {
            0x4B => {
                if o.person >= 0x1A || o.level >= 50 {
                    Some("더 이상 레벨을 올릴 수 없습니다.".into())
                } else {
                    None
                }
            }
            0x4C => {
                if o.job >= 0x27 {
                    Some("클래스 업을 할 수 없는 부대입니다.".into())
                } else if o.job % 3 == 2 {
                    Some("더 이상 클래스를 올릴 수 없습니다.".into())
                } else if (o.level as u32) < (o.job as u32 % 3 + 1) * 15 {
                    Some(format!("다음 클래스는 레벨이 {}이상 필요합니다.", (o.job as u32 % 3 + 1) * 15))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// 인수 승급 한 걸음 (원작 FUN_0041fa2b, 단위 ×1.5): 최대 HP·MP +지금 병과 폭×2 후 가득, 돌기 → SE33 밝아짐 16단위 →
    /// 병과 +1 → SE12 어두워짐 16단위 → "%s%s %s%s 클래스가 올라갔다!" + 새 병과에서 처음 배울 수 있고 레벨이 된 책략. 끝나면 true
    fn promote_step(&mut self, target: usize, t: u32) -> bool {
        match t {
            0 => {
                let (jobs, items, tick) = (self.jobs.clone(), self.items.clone(), self.anim_tick);
                let un = &mut self.units[target];
                un.off.promote_gain(&jobs);
                un.max_hp = un.off.hp_max(&items) as i32;
                un.hp = un.max_hp;
                un.mp = un.off.mp_max(&items) as i32;
                un.pose = None;
                un.motion = Some((11, tick));
            }
            PROMO_SPIN => {
                self.units[target].motion = None;
                self.sounds.push("SE33.WAV".into());
            }
            _ if t == PROMO_SWAP - 1 => {
                let un = &mut self.units[target];
                un.off.job += 1;
                un.job = un.off.job;
                un.sprite_idx = sprite_index(un.person, un.job, un.side);
                (un.sprite, un.atk, un.spc) = (None, None, None);
            }
            PROMO_SWAP if self.units[target].spc.is_some() => self.sounds.push("SE12.WAV".into()),
            PROMO_END => {
                let un = &self.units[target];
                let name: String = self.names.get(un.person).map_or("", |s| s.as_str()).chars().filter(|c| !c.is_ascii_digit()).collect();
                let job = self.job_names.get(un.job as usize).cloned().unwrap_or_default();
                let last_l = job.chars().last().is_some_and(|c| (c as u32).checked_sub(0xAC00).is_some_and(|n| n % 28 == 8));
                let ro = if has_batchim(&job) && !last_l { "으로" } else { "로" };
                let mut msgs = VecDeque::new();
                msgs.push_back(format!("{name}{} {job}{ro} 클래스가 올라갔다!", if has_batchim(&name) { "은" } else { "는" }));
                for st in self.strategies.iter() {
                    let at = |j: u8| st.learn.get(j as usize).copied().unwrap_or(0);
                    if at(un.job - 1) == 0 && at(un.job) != 0 && at(un.job) <= un.off.level {
                        msgs.push_back(format!("책략「{}」{} 배웠다!", st.name, if has_batchim(&st.name) { "을" } else { "를" }));
                    }
                }
                self.cast_log.push(format!("@승급 {} → 병과 {} HP {}", un.person, un.job, un.max_hp));
                // 돌기·SE11 은 건너뜀
                self.lvup = Some(LvUp { u: target, msgs, t: 28 });
            }
            _ => {}
        }
        t >= PROMO_END && !self.run_levelup()
    }

    /// 소모품 사용 (원작 아이템 종류 0x3f HP, 0x40 MP, 0x41~0x45 상태 치료, 0x46~0x4a 능력 열매, 0x4b 경험, 0x4c 인수 = promote_step)
    /// 도구를 그 부대에 쓸 수 있나 (원작 FUN_0041ea39: 약은 해당 상태일 때만)
    fn tool_ok(&self, inv: usize, t: usize) -> bool {
        let Some(&(it, _)) = self.inventory.get(inv) else { return false };
        let ty = self.items.get(it as usize * 25 + 17).copied().unwrap_or(0);
        let st = self.units[t].status;
        match ty {
            0x41 => st & status::CONFUSE != 0,
            0x42 => st & status::POISON != 0,
            0x43 => st & status::PARALYZE != 0,
            0x44 => st & status::SEAL != 0,
            0x45 => st != 0,
            _ => true,
        }
    }

    fn use_tool(&mut self, inv: usize, t: usize) -> String {
        let Some(&(it, _)) = self.inventory.get(inv) else { return String::new() };
        self.inventory.remove(inv);
        let rec = |i: usize| self.items.get(it as usize * 25 + i).copied().unwrap_or(0);
        let (ty, v) = (rec(17), rec(21) as i32);
        let jobs = self.jobs.clone();
        let items = self.items.clone();
        let mid = (self.units[t].x * CELL + CELL / 2, self.units[t].y * CELL + CELL / 2);
        let un = &mut self.units[t];
        match ty {
            0x3F => {
                let h = if v == 0xFF { un.max_hp } else { v }.min(un.max_hp - un.hp).max(0);
                un.hp += h;
                format!("+{h}")
            }
            0x40 => {
                let m = v.min(un.off.mp_max(&items) as i32 - un.mp).max(0);
                un.mp += m;
                format!("MP+{m}")
            }
            0x41 => {
                un.status &= !status::CONFUSE;
                self.fx_req = Some((44, vec![mid]));
                "혼란 회복".into()
            }
            0x42 => {
                un.status &= !status::POISON;
                self.fx_req = Some((44, vec![mid]));
                "해독".into()
            }
            0x43 => {
                un.status &= !status::PARALYZE;
                self.fx_req = Some((44, vec![mid]));
                "포박 회복".into()
            }
            0x44 => {
                un.status &= !status::SEAL;
                self.fx_req = Some((44, vec![mid]));
                "봉책 회복".into()
            }
            0x45 => {
                un.status = 0;
                self.fx_req = Some((44, vec![mid]));
                "모두 회복".into()
            }
            0x46..=0x4A => {
                // 원작 FUN_0041f5d0: 무력·지력·통솔·민첩·운 열매는 기본치(+0x21.., 상한 50 = 표시 100)에 v/2(+1 = 표시 +2)를 올려 성장 등급을 높이고,
                // 실제 능력치(+0x15.., 상한 255)에도 v/2(+1)를 더하며, 해당 능력 일시 상승 버프(FUN_00441aef)와 MEFF 34..37 연출까지 걸어 줌
                let k = [0usize, 2, 1, 3, 4][(ty - 0x46) as usize];
                let add = (v / 2).max(1);
                un.off.stats[k] = (un.off.stats[k] + add as u16).min(255);
                un.off.base[k] = (un.off.base[k].saturating_add(add as u8)).min(50);
                un.state[k] = match un.state[k] {
                    0..=2 => 3,
                    _ => 6,
                };
                self.fx_req = Some((Self::stat_fx_id(k as u8, true), vec![mid]));
                let names = ["무력", "통솔력", "지력", "민첩성", "운"];
                format!("{}+{v}", names[k])
            }
            0x4B => {
                // 원작 FUN_0041f929: 경험의 열매는 경험치+100(레벨업)과 함께 HP·MP 도 최대치까지 모두 회복시킴
                let ups = un.off.gain_exp(&jobs, v as u32);
                un.max_hp = un.off.hp_max(&items) as i32;
                un.hp = un.max_hp;
                un.mp = un.off.mp_max(&items) as i32;
                if ups > 0 {
                    let lv = un.off.level as i32;
                    self.levelups.push_back((t, lv));
                }
                format!("경험+{v}")
            }
            _ => String::new(),
        }
    }

    /// 행동 메뉴 항목 (이름, 쓸 수 있나)
    fn menu_items(&self, u: usize) -> Vec<(&'static str, bool)> {
        let (x, y) = (self.units[u].x, self.units[u].y);
        // 원작 명령창 (대화상자 279): 공격·책략·도구·대기·취소 — 못 쓰는 것은 꺼짐
        vec![
            ("공격", !self.targets_from(u, (x, y)).is_empty()),
            ("책략", !self.known_strategies(u).is_empty()),
            ("도구", self.units[u].side == Side::Player && !self.tool_list().is_empty()),
            ("대기", true),
            ("취소", true),
        ]
    }

    /// 책략·도구 목록 창 (x, y, 폭, 높이) — 최대 12줄까지만 한 화면에 표시하고 초과분은 스크롤
    fn strat_box(&self, n: usize) -> (i32, i32, i32, i32) {
        let vis = n.clamp(1, LIST_VIS) as i32;
        let h = 32 + vis * LIST_ROW_H + 10;
        (170, (224 - h / 2).max(TOP_BAR + 6), 300, h)
    }

    fn clamp_popup_list(&mut self, n: usize) {
        self.list_drag = None;
        if n == 0 {
            self.list_top = 0;
            self.list_sel = 0;
            return;
        }
        self.list_sel = self.list_sel.min(n - 1);
        let max_top = n.saturating_sub(LIST_VIS);
        self.list_top = self.list_top.min(max_top);
        if self.list_sel < self.list_top {
            self.list_top = self.list_sel;
        } else if self.list_sel >= self.list_top + LIST_VIS {
            self.list_top = self.list_sel + 1 - LIST_VIS;
        }
    }

    /// 책략·도구 목록 입력 처리 (드래그 스크롤·▲/▼ 버튼·스크롤바 트랙·마우스 휠·방향키 모두 지원)
    fn step_popup_list(&mut self, n: usize, inp: &Input, tap_any: bool, cancel: bool) -> PopupPick {
        if cancel {
            self.list_drag = None;
            return PopupPick::Close;
        }
        if n == 0 {
            return if tap_any { PopupPick::Close } else { PopupPick::None };
        }
        let max_top = n.saturating_sub(LIST_VIS);
        self.list_sel = self.list_sel.min(n - 1);
        self.list_top = self.list_top.min(max_top);
        let (bx, by, w, h) = self.strat_box(n);
        let row_y0 = by + 30;
        let row_y1 = row_y0 + n.min(LIST_VIS) as i32 * LIST_ROW_H;
        let keys = inp.pressed & (key::DOWN | key::UP) != 0;
        if inp.pressed & key::DOWN != 0 {
            self.list_sel = (self.list_sel + 1) % n;
        }
        if inp.pressed & key::UP != 0 {
            self.list_sel = (self.list_sel + n - 1) % n;
        }
        if keys {
            if self.list_sel < self.list_top {
                self.list_top = self.list_sel;
            }
            if self.list_sel >= self.list_top + LIST_VIS {
                self.list_top = self.list_sel + 1 - LIST_VIS;
            }
        }
        if let Some((sy, stop, moved, k)) = self.list_drag {
            match inp.mouse {
                Some((_, my)) if inp.held & key::DECIDE != 0 => {
                    if k == usize::MAX && n > LIST_VIS {
                        // 스크롤바 막대 직접 끌기
                        let th = (row_y1 - row_y0 - 40).max(1);
                        let pos = (my - (row_y0 + 20)).clamp(0, th);
                        self.list_top = ((pos as usize * max_top) / th as usize).min(max_top);
                        self.list_sel = self.list_sel.clamp(self.list_top, (self.list_top + LIST_VIS - 1).min(n - 1));
                        self.list_drag = Some((sy, stop, true, usize::MAX));
                        return PopupPick::None;
                    }
                    let moved = moved || (n > LIST_VIS && (my - sy).abs() >= LIST_ROW_H / 2);
                    if moved && n > LIST_VIS {
                        let t = stop as i32 - (my - sy) / LIST_ROW_H;
                        self.list_top = t.clamp(0, max_top as i32) as usize;
                        self.list_sel = self.list_sel.clamp(self.list_top, (self.list_top + LIST_VIS - 1).min(n - 1));
                    } else if n <= LIST_VIS && my >= row_y0 && my < row_y1 {
                        let cur_k = self.list_top + ((my - row_y0) / LIST_ROW_H) as usize;
                        if cur_k < n {
                            self.list_sel = cur_k;
                            self.list_drag = Some((sy, stop, false, cur_k));
                            return PopupPick::None;
                        }
                    }
                    self.list_drag = Some((sy, stop, moved, k));
                    return PopupPick::None;
                }
                _ => {
                    self.list_drag = None;
                    if !moved {
                        let pick_k = inp
                            .mouse
                            .and_then(|(mx, my)| {
                                let right_limit = if n > LIST_VIS { bx + w - 28 } else { bx + w };
                                (mx >= bx && mx < right_limit && my >= row_y0 && my < row_y1)
                                    .then(|| self.list_top + ((my - row_y0) / LIST_ROW_H) as usize)
                            })
                            .unwrap_or(k);
                        if pick_k < n {
                            self.list_sel = pick_k;
                            return PopupPick::Row(pick_k);
                        }
                    }
                    return PopupPick::None;
                }
            }
        }
        if inp.hover && inp.held & key::DECIDE == 0 {
            if let Some((mx, my)) = inp.mouse {
                let right_limit = if n > LIST_VIS { bx + w - 28 } else { bx + w };
                if mx >= bx && mx < right_limit && my >= row_y0 && my < row_y1 {
                    let k = self.list_top + ((my - row_y0) / LIST_ROW_H) as usize;
                    if k < n {
                        self.list_sel = k;
                    }
                }
            }
        }
        if tap_any {
            if let Some((mx, my)) = inp.mouse {
                if inp.click {
                    if mx < bx || mx >= bx + w || my < by || my >= by + h {
                        return PopupPick::Close;
                    }
                    if n > LIST_VIS && mx >= bx + w - 28 {
                        if my < row_y0 + 20 {
                            self.list_top = self.list_top.saturating_sub(LIST_VIS / 2);
                            self.list_sel = self.list_top;
                        } else if my >= row_y1 - 20 {
                            self.list_top = (self.list_top + LIST_VIS / 2).min(max_top);
                            self.list_sel = (self.list_top + LIST_VIS - 1).min(n - 1);
                        } else {
                            let th = (row_y1 - row_y0 - 40).max(1);
                            let pos = (my - (row_y0 + 20)).clamp(0, th);
                            self.list_top = ((pos as usize * max_top) / th as usize).min(max_top);
                            self.list_sel = self.list_sel.clamp(self.list_top, (self.list_top + LIST_VIS - 1).min(n - 1));
                            self.list_drag = Some((my, self.list_top, true, usize::MAX));
                        }
                        return PopupPick::None;
                    }
                    if my >= row_y0 && my < row_y1 {
                        let k = self.list_top + ((my - row_y0) / LIST_ROW_H) as usize;
                        if k < n {
                            self.list_sel = k;
                            // 손을 뗄 때 확정 (그사이 위아래로 끌면 스크롤, 대상 선택 창으로의 오작동 클릭 방지)
                            self.list_drag = Some((my, self.list_top, false, k));
                        }
                    }
                    return PopupPick::None;
                }
                // 마우스 커서가 있는 상태에서 키보드 Enter·Space 를 누른 경우 현재 강조 줄 확정
                return PopupPick::Row(self.list_sel);
            }
            return PopupPick::Row(self.list_sel);
        }
        PopupPick::None
    }

    /// 행동 명령창 좌표: 화면 최하단·최우측 부대에서도 창 전체(5줄=154px)가 잘리지 않고 부대·정보창과 절대 겹치지 않게 배치
    fn menu_pos(&self, u: usize) -> (i32, i32) {
        let (sx, sy) = (self.units[u].x * CELL - self.cam.0, self.units[u].y * CELL - self.cam.1);
        let h = self.menu_items(u).len() as i32 * 30 + 4;
        let bx = if sx + 56 + 120 <= 636 { sx + 56 } else { (sx - 128).max(4) };
        let (min_y, max_y) = if bx < 408 {
            // 부대가 하단 절반(sy >= 240)에 있으면 정보창이 상단(y=28..124)으로 비켜서고, 상단 절반이면 정보창이 하단(y=384..480)에 놓임
            if sy >= 240 {
                (TOP_BAR + 104, 480 - h - 6)
            } else {
                (TOP_BAR + 4, 380 - h)
            }
        } else {
            (TOP_BAR + 4, 480 - h - 6)
        };
        let by = (sy - 8).clamp(min_y, max_y);
        (bx, by)
    }

    /// 부대 정보창(404×96) 자동 회피 배치: 명령창·책략/도구창·이동/공격/책략 선택 가능 칸과 절대 겹치지 않는 자리에 놓거나 팝업 중에는 숨김
    fn unit_box_pos(&self, u: usize) -> Option<(i32, i32)> {
        let un = self.units.get(u)?;
        let (sx, sy) = (un.x * CELL - self.cam.0, un.y * CELL - self.cam.1);
        match &self.phase {
            // 책략·도구 목록 및 시스템 메뉴·이동 연출 중에는 정보창을 띄우지 않아 팝업/부대와 겹치지 않게 함
            Phase::StratList { .. } | Phase::ToolList { .. } | Phase::Sys { .. } | Phase::Moving { .. } => None,
            Phase::Menu { unit, .. } => {
                let usy = self.units[*unit].y * CELL - self.cam.1;
                Some(if usy >= 240 { (0, TOP_BAR + 4) } else { (0, 384) })
            }
            Phase::Deploy => {
                let slot_hits = |by: i32| -> usize {
                    let u_hit = usize::from(sx < 408 && sy + CELL > by - 4 && sy < by + 100);
                    let s_hit = self
                        .deploy_slots
                        .iter()
                        .filter(|s| {
                            let (tx, ty) = (s.x * CELL - self.cam.0, s.y * CELL - self.cam.1);
                            tx + CELL > -4 && tx < 408 && ty + CELL > by - 4 && ty < by + 100
                        })
                        .count();
                    u_hit * 100 + s_hit
                };
                Some(if slot_hits(384) == 0 || slot_hits(384) <= slot_hits(TOP_BAR + 4) {
                    (0, 384)
                } else {
                    (0, TOP_BAR + 4)
                })
            }
            Phase::Selected { cells, .. }
            | Phase::Peek { cells, .. }
            | Phase::Targeting { cells, .. }
            | Phase::StratTarget { cells, .. }
            | Phase::ToolTarget { cells, .. } => {
                let mut guard: Vec<(i32, i32)> = Vec::with_capacity(cells.len() + 20);
                guard.push((un.x, un.y));
                if self.hover_cell.is_none() {
                    guard.push(self.cursor);
                }
                guard.extend(cells.iter().copied());
                if matches!(self.phase, Phase::Selected { .. } | Phase::Peek { .. }) {
                    guard.extend(self.attack_cells(u, (un.x, un.y)));
                }
                if let (Phase::StratTarget { unit, sid, .. }, Some(aim)) = (&self.phase, self.strat_aim) {
                    guard.extend(self.strat_area_cells(*unit, *sid, aim));
                }
                let mm = self.minimap_rect();
                let hits = |bx: i32, by: i32| -> bool {
                    if let Some((mx, my, mw, mh)) = mm {
                        if bx + 404 > mx - 4 && mx + mw > bx - 4 && by + 96 > my - 4 && my + mh > by - 4 {
                            return true;
                        }
                    }
                    guard.iter().any(|&(gx, gy)| {
                        let (tx, ty) = (gx * CELL - self.cam.0, gy * CELL - self.cam.1);
                        tx + CELL > bx - 4 && tx < bx + 408 && ty + CELL > by - 4 && ty < by + 100
                    })
                };
                for (bx, by) in [(0, 384), (0, TOP_BAR + 4), (236, 384), (236, TOP_BAR + 4)] {
                    if !hits(bx, by) {
                        return Some((bx, by));
                    }
                }
                if matches!(self.phase, Phase::Peek { .. }) {
                    Some(if sy >= 240 { (0, TOP_BAR + 4) } else { (0, 384) })
                } else {
                    // 화면 네 구석 모두 선택 가능한 칸이 걸쳐 있는 광역 사거리일 때는 칸 선택 동안 정보창을 비워 모든 칸을 노출
                    None
                }
            }
            _ => Some(if sx < 408 && sy + CELL > 380 { (0, TOP_BAR + 4) } else { (0, 384) }),
        }
    }


    /// 공격 연출 (원작 FUN_00405aa4 + FUN_00404849 + FUN_004044e6 + FUN_00405be9). 끝나면 true
    pub fn attack_step(&mut self, a: usize, d: usize, t: u32) -> bool {
        if t == 0 {
            self.resolve(a, d);
            self.strike_t = 0;
            self.killed_by = None;
            self.chained = false;
            self.pending_flush = None;
            self.dmg_nums.clear();
            self.atk_exp = (self.units[a].side == Side::Player).then(|| (a, self.units[a].off.exp, self.units[a].off.level));
        }
        if let Phase::Attack { t: tt, .. } = &mut self.phase {
            *tt += 1;
        }
        if self.step_bean_anim() {
            return false;
        }
        // 광역 물리 공격(사모·중포차 등)의 대상별 피해 창·콩주머니 및 공격자 경험치 창 대기열을 차례로 진행
        if self.strike_t == 0 {
            if self.dmg_win.is_some() {
                if self.dmg_win.as_ref().is_some_and(|w| w.t < 40) {
                    return false;
                }
                let bean_after = self.dmg_win.as_mut().and_then(|w| w.after_bean.take());
                self.dmg_win = None;
                if let Some(bean) = bean_after {
                    self.bean_queue.push_back(bean);
                    let _ = self.step_bean_anim();
                    return false;
                }
            }
            if let Some(next_w) = self.dmg_queue.pop_front() {
                let (wx, wy) = (self.units[next_w.u].x, self.units[next_w.u].y);
                if wx * CELL < self.cam.0 + 48 || wx * CELL > self.cam.0 + 544 || wy * CELL < self.cam.1 + TOP_BAR + 24 || wy * CELL > self.cam.1 + 384 {
                    self.focus(wx, wy);
                }
                self.dmg_win = Some(next_w);
                return false;
            }
            if let Some(fx_u) = self.pending_flush.take() {
                self.flush_exp(fx_u);
                if let Some(next_w) = self.dmg_queue.pop_front() {
                    self.dmg_win = Some(next_w);
                    return false;
                }
            }
        }
        if let Some(strike) = self.strikes.front().cloned() {
            let x = strike.attacker;
            let Some(first) = strike.targets.first() else {
                self.strikes.pop_front();
                return false;
            };
            let y0 = first.target;
            let crit = strike.crit;
            let multi = strike.targets.len() > 1;
            // 회심 공격 외침 (원작 FUN_00405aa4 → FUN_0040c4b2): 타격 전에 25 % 로 대사 (빗나가도 회심 판정이면 발동)
            if self.strike_t == 0 && crit && !self.shout_checked {
                self.shout_checked = true;
                if self.rand(100) < 25 {
                    self.shout = Some(self.units[x].person);
                    return false;
                }
            }
            // 원작 단위 8 (12틱): 회심이면 기 모으기 6단위 (9틱, SE33), 활·궁기병(그룹 2·4)은 그다음 8단위 (12틱) 멈춤
            if self.strike_t == 12 {
                if crit && !self.charged {
                    self.charged = true;
                    self.charge = Some(0);
                    self.sounds.push("SE33.WAV".into());
                    let m = format!("@회심 {}", self.units[x].person);
                    self.cast_log.push(m);
                }
                if let Some(c) = self.charge {
                    if c < 9 {
                        self.charge = Some(c + 1);
                        return false;
                    }
                    self.charge = None;
                }
                if matches!(self.group(x), 2 | 4) && self.bow_hold < 12 {
                    self.bow_hold += 1;
                    return false;
                }
            }
            let st = self.strike_t;
            self.strike_t += 1;
            if st == 0 {
                self.charged = false;
                self.charge = None;
                self.bow_hold = 0;
                self.dmg_nums.clear();
                let (ux, uy, vx, vy) = (self.units[x].x, self.units[x].y, self.units[y0].x, self.units[y0].y);
                self.units[x].dir = if (vx - ux).abs() > (vy - uy).abs() { if vx < ux { 2 } else { 3 } } else if vy < uy { 1 } else { 0 };
                self.units[x].pose = Some(6);
                // 맞는 쪽들은 공격자를 봄 (원작 FUN_004379c9 / FUN_004040e5, 끝나면 되돌림)
                self.def_dirs.clear();
                let face_atk = match self.units[x].dir {
                    0 => 1,
                    1 => 0,
                    2 => 3,
                    _ => 2,
                };
                for hit in &strike.targets {
                    let yt = hit.target;
                    self.def_dirs.push((yt, self.units[yt].dir));
                    self.units[yt].dir = face_atk;
                }
                let tids: Vec<String> = strike.targets.iter().map(|h| self.units[h.target].person.to_string()).collect();
                let m = format!("@공격 {}→{}", self.units[x].person, tids.join(","));
                self.cast_log.push(m);
            }
            // 원작 FUN_00404849 시간표 (단위 1/20 초 = 1.5틱): 공격자는 일제 타격당 단 한 번만 휘두름
            if st == 3 {
                let g = self.group(x);
                let se = if matches!(g, 0 | 1 | 7 | 9 | 10 | 14 | 15 | 18) { 0x22 } else if matches!(g, 2 | 4) { 0x25 } else { 0x20 };
                self.sounds.push(format!("SE{se:02}.WAV"));
            }
            // 주 대상은 st=20 피격·st=26 숫자 표시 (원작 단위 13·17), 주변 대상들은 이어서 4틱 간격으로 피격·숫자 표시 (원작 FUN_004044e6)
            for (k, hit) in strike.targets.iter().enumerate() {
                let hit_st = 20 + (k as u32) * 4;
                let num_st = if k == 0 { 26 } else { hit_st + 3 };
                let y = hit.target;
                let is_crit = crit && k == 0;
                if st == hit_st {
                    let (vx, vy) = (self.units[y].x, self.units[y].y);
                    let before = (
                        self.units[y].hp,
                        self.units[y].mp,
                        self.units[y].off.exp as i32,
                        self.units[y].off.gear_exp[1].min(100) as i32,
                    );
                    let mut hp_after_hit = self.units[y].hp;
                    let mut bean_after = None;
                    // 장비 경험치 (원작 FUN_00406163 → FUN_00405fcc / FUN_00405be9):
                    // 공격자 무기는 타격 전체 중 최대치 1회만 정산하고, 맞은 쪽 방어구는 대상마다 즉시 정산
                    let (lx, ly) = (self.units[x].level, self.units[y].level);
                    if self.weapon_stat(x) == Some(0) {
                        let wk = if hit.dmg.is_none() { 1 } else if ly < lx { 2 } else { 3 };
                        match self.strike_wexp.iter_mut().find(|r| r.0 == x) {
                            Some(r) => r.1 = r.1.max(wk),
                            None => self.strike_wexp.push((x, wk)),
                        }
                    }
                    let alv0 = self.units[y].off.armor.map(|a| a.1);
                    self.gear_exp(y, 1, if hit.dmg.is_none() { 1 } else if lx < ly { 3 } else { 4 });
                    // 맞는 소리 (원작 FUN_004044e6: 실제 피해 없음 30, 맞음 35, 회심이면 +1)
                    let dealt = hit.dmg.unwrap_or(0) > 0;
                    self.sounds.push(format!("SE{:02}.WAV", if dealt { 35 } else { 30 } + is_crit as u32));
                    let text = match hit.dmg {
                        None => {
                            self.units[y].pose = Some(2);
                            "빗나감".to_string()
                        }
                        Some(v) if hit.mp_dmg => {
                            // 용린갑옷: MP 로 받음
                            let m = v.min(self.units[y].mp).max(0);
                            self.units[y].mp -= m;
                            hp_after_hit = self.units[y].hp;
                            self.units[y].pose = Some(if m > 0 { 9 } else { 2 });
                            if hit.set_status != 0 && self.units[y].hp > 0 {
                                self.units[y].status |= hit.set_status;
                            }
                            format!("MP-{m}")
                        }
                        Some(v) => {
                            self.units[y].hp -= v;
                            hp_after_hit = self.units[y].hp;
                            self.units[y].pose = Some(if v > 0 { 9 } else { 2 });
                            if v > 0 && self.units[y].hp > 0 {
                                if hit.set_status != 0 {
                                    self.units[y].status |= hit.set_status;
                                }
                                if let Some(bean) = self.trigger_bean(y) {
                                    hp_after_hit = bean.1;
                                    bean_after = Some(bean);
                                }
                            }
                            if hp_after_hit <= 0 {
                                self.killed_by = Some(x);
                            }
                            if is_crit { format!("치명타 {v}") } else { format!("{v}") }
                        }
                    };
                    // 경험치 (원작 FUN_00403afb, 빗나가도): 쓰러뜨렸으면 큰 값 (승리 목표 장수면 2배), × 장비 기본치/10.
                    // 공격자와 반격하는 쪽 모두 — 그 부대의 타격 중 가장 큰 값을 타격이 끝난 뒤 한 번에
                    if self.units[x].side == Side::Player {
                        let killed = hp_after_hit <= 0;
                        let mut e = Self::exp_for(self.units[x].level, self.units[y].level, killed);
                        if killed && self.win_target == Some(self.units[y].person) {
                            e *= 2;
                        }
                        let e = self.units[x].off.gear_base(&self.items.clone()) * e / 10;
                        match self.strike_exp.iter_mut().find(|r| r.0 == x) {
                            Some(r) => r.1 = r.1.max(e),
                            None => self.strike_exp.push((x, e)),
                        }
                    }
                    if hit.dmg.is_some() {
                        let un = &self.units[y];
                        let mut w = self.make_dmg_win(y, (before.0, hp_after_hit.max(0)), (before.1, un.mp), (before.2.min(100), un.off.exp.min(100) as i32));
                        let aex_to = if un.off.armor.map(|a| a.1) > alv0 || un.off.gear_exp[1] == 0xFF { 100 } else { un.off.gear_exp[1].min(100) as i32 };
                        w.aex = (before.3, aex_to);
                        w.after_bean = bean_after;
                        if multi {
                            self.dmg_queue.push_back(w);
                        } else {
                            self.dmg_win = Some(w);
                        }
                    } else if !multi || k == 0 {
                        self.popup = Some((vx * CELL + 8 - self.cam.0, vy * CELL - 8 - self.cam.1, text, 24));
                    }
                }
                if st == num_st {
                    if let Some(v) = hit.dmg.filter(|&v| v > 0) {
                        self.dmg_nums.push((y, v, hit.mp_dmg));
                    }
                }
            }
            let end_swing = 38 + (strike.targets.len().saturating_sub(1) as u32) * 4;
            if st == end_swing {
                for hit in &strike.targets {
                    if self.units[hit.target].hp > 0 {
                        self.units[hit.target].pose = None;
                    }
                }
            }
            let finish_st = if !multi && self.dmg_win.is_some() { 60 } else { end_swing + 3 };
            if st >= finish_st {
                for (u_id, orig_dir) in self.def_dirs.drain(..) {
                    self.units[u_id].dir = orig_dir;
                    if self.units[u_id].pose == Some(2) {
                        self.units[u_id].pose = None;
                    }
                }
                let bean_after = self.dmg_win.as_mut().and_then(|w| w.after_bean.take());
                self.dmg_nums.clear();
                self.dmg_win = None;
                self.units[x].pose = None;
                for hit in &strike.targets {
                    self.units[hit.target].pose = None;
                }
                self.strikes.pop_front();
                self.strike_t = 0;
                self.shout_checked = false;
                self.strikes.retain_mut(|s| {
                    if self.units[s.attacker].hp <= 0 {
                        return false;
                    }
                    s.targets.retain(|h| self.units[h.target].hp > 0);
                    !s.targets.is_empty()
                });
                if let Some(bean) = bean_after {
                    self.bean_queue.push_back(bean);
                }
                // 피해 창 대기열·콩주머니를 먼저 돌린 뒤 공격자 경험치·무기 경험치 정산 (원작 FUN_00406851: FUN_00405be9 → FUN_00405fcc)
                let need_flush = self.strikes.front().map(|s| s.attacker) != Some(x);
                if !self.bean_queue.is_empty() || !self.dmg_queue.is_empty() {
                    if need_flush {
                        self.pending_flush = Some(x);
                    }
                    if !self.bean_queue.is_empty() {
                        let _ = self.step_bean_anim();
                    } else if let Some(next_w) = self.dmg_queue.pop_front() {
                        self.dmg_win = Some(next_w);
                    }
                } else if need_flush {
                    self.flush_exp(x);
                    if let Some(next_w) = self.dmg_queue.pop_front() {
                        self.dmg_win = Some(next_w);
                    }
                }
            }
            return false;
        }
        // 레벨업 연출 (경험치 창 뒤, 원작 FUN_00408d42 → FUN_00407758)
        if self.run_levelup() {
            return false;
        }
        // 방천화극('.'): 주 대상을 쓰러뜨리면 사거리 안 다른 적을 이어서 공격 — 한 번만 (원작 FUN_0043cbeb / FUN_0043fbea)
        if !self.chained && self.units[d].hp <= 0 && self.units[a].hp > 0 && self.sp(a, 0x2E).is_some() {
            let from = (self.units[a].x, self.units[a].y);
            if let Some(n) = self.targets_from(a, from).into_iter().find(|&t| self.units[t].hp > 0) {
                let (nx, ny) = (self.units[n].x, self.units[n].y);
                if nx * CELL < self.cam.0 + 48 || nx * CELL > self.cam.0 + 544 || ny * CELL < self.cam.1 + TOP_BAR + 24 || ny * CELL > self.cam.1 + 384 {
                    self.focus(nx, ny);
                }
                self.killed_by = None;
                self.chained = true;
                self.resolve(a, n);
                self.strike_t = 0;
                return false;
            }
        }
        // 쓰러진 부대는 사건 검사 뒤 퇴각 (retreat_fallen)
        true
    }

    /// 부대 x 의 쌓인 경험치·무기 경험치를 한 번에 정산하고 창을 대기열에 넣음 (원작 FUN_00405fcc: FUN_00452964 → FUN_004086c6 / FUN_00408d42)
    fn flush_exp(&mut self, x: usize) {
        let e = self.strike_exp.iter().position(|r| r.0 == x).map(|i| self.strike_exp.remove(i).1).unwrap_or(0);
        let wk = self.strike_wexp.iter().position(|r| r.0 == x).map(|i| self.strike_wexp.remove(i).1).unwrap_or(0);
        if (e == 0 && wk == 0) || self.units[x].hp <= 0 {
            return;
        }
        let (ex0, lv0) = (self.units[x].off.exp, self.units[x].off.level);
        let (wex0, wlv0) = (self.units[x].off.gear_exp[0].min(100) as i32, self.units[x].off.weapon.map(|w| w.1));
        if wk > 0 {
            self.gear_exp(x, 0, wk);
        }
        if e > 0 {
            let m = format!("@경험치 {} +{e}", self.units[x].person);
            self.cast_log.push(m);
            let ups = self.units[x].off.gain_exp(&self.jobs.clone(), e);
            if ups > 0 {
                let lv = self.units[x].off.level as i32;
                self.levelups.push_back((x, lv));
            }
        }
        let o = &self.units[x].off;
        let to = if o.level > lv0 { 100 } else { o.exp.min(100) as i32 };
        let wex_to = if o.weapon.map(|w| w.1) > wlv0 || o.gear_exp[0] == 0xFF { 100 } else { o.gear_exp[0].min(100) as i32 };
        if to != ex0.min(100) as i32 || wex_to != wex0 {
            let un = &self.units[x];
            let mut w = self.make_dmg_win(x, (un.hp, un.hp), (un.mp, un.mp), (ex0.min(100) as i32, to));
            w.wex = (wex0, wex_to);
            self.dmg_queue.push_back(w);
        }
    }

    /// 레벨업 연출 한 걸음. 진행 중이면 true
    pub fn run_levelup(&mut self) -> bool {
        if self.lvup.is_none() && self.run_gearup() {
            return true;
        }
        // 원작 단위 → 30틱: 돌기 9장 × 2단위 = 27틱, 알림 (메시지 속도 1 + 1) × 10 × 0.1 초 = 60틱 (FUN_0042ec06)
        const SPIN: u32 = 27;
        const SHOW: u32 = 60;
        if self.lvup.is_none() {
            let Some((u, lv)) = self.levelups.pop_front() else { return false };
            // 레벨·최대 HP 는 여기서 반영 (경험치 창까지는 옛 레벨)
            let items = self.items.clone();
            let un = &mut self.units[u];
            let old_max = un.max_hp;
            un.max_hp = un.off.hp_max(&items) as i32;
            un.hp += un.max_hp - old_max;
            un.level = lv;
            let un = &self.units[u];
            let name = self.unit_display_name(un.person);
            // 원작 "%s%s 레벨 %u%s 되었다!" / "책략「%s」%s 배웠다!"
            let mut msgs = VecDeque::new();
            msgs.push_back(format!("{name}{} 레벨 {lv}{} 되었다!", if has_batchim(&name) { "은" } else { "는" }, if has_batchim(&lv.to_string()) { "이" } else { "가" }));
            for st in self.strategies.iter() {
                if st.learn.get(un.job as usize).is_some_and(|&l| l as i32 == lv) {
                    msgs.push_back(format!("책략「{}」{} 배웠다!", st.name, if has_batchim(&st.name) { "을" } else { "를" }));
                }
            }
            let t = self.anim_tick;
            self.units[u].pose = None;
            self.units[u].motion = Some((11, t));
            self.cast_log.push(format!("@레벨업 {} → {lv}", self.units[u].person));
            self.lvup = Some(LvUp { u, msgs, t: 0 });
            return true;
        }
        let l = self.lvup.as_mut().unwrap();
        if l.t == SPIN {
            self.sounds.push("SE11.WAV".into());
        }
        if l.t >= SPIN + SHOW {
            l.msgs.pop_front();
            l.t = SPIN;
            if l.msgs.is_empty() {
                // 알림이 끝나면 원래 그림으로 (원작은 연출 뒤 맵을 다시 그리면서 보통 자세로 돌아감)
                let u = l.u;
                self.lvup = None;
                if matches!(self.units[u].motion, Some((11, _))) {
                    self.units[u].motion = None;
                }
            }
        }
        true
    }

    /// 장비 레벨업 연출 한 걸음 (원작 FUN_004087df). 진행 중이면 true.
    /// 무기: 돌기(동작 12) → 휘두르기 2번(동작 7, SE07) → 승리 자세(동작 1, SE08). 방어구: 돌기 → 막기(동작 2) → 막기 → 승리 자세.
    /// 그다음 SE13 + "무기 레벨 업!"/"방어구 레벨 업!" 알림, 가운데 256×96 결과 창 (아이템·Lv, 장수 "장비중", 능력 +전 -> +후)
    fn run_gearup(&mut self) -> bool {
        if self.gear_anim.is_none() {
            let Some(g) = self.gearups.pop_front() else { return false };
            if !self.units.get(g.u).is_some_and(|u| u.visible) {
                return true;
            }
            self.units[g.u].pose = None;
            // 원작 FUN_0045976f: 그 부대가 보이게 화면 이동
            let (x, y) = (self.units[g.u].x, self.units[g.u].y);
            if x * CELL < self.cam.0 + 48 || x * CELL > self.cam.0 + 544 || y * CELL < self.cam.1 + 48 || y * CELL > self.cam.1 + 384 {
                self.focus(x, y);
            }
            self.gear_anim = Some(g);
        }
        let mut g = self.gear_anim.unwrap();
        let t = g.t;
        let tick = self.anim_tick;
        let set = |b: &mut Self, m: u8| b.units[g.u].motion = Some((m, tick));
        if t == 0 {
            set(self, 12);
        }
        if g.slot == 0 {
            if t == 15 || t == 27 {
                set(self, 7);
                self.sounds.push("SE07.WAV".into());
            }
        } else if t == 15 || t == 30 {
            set(self, 2);
            self.sounds.push("SE08.WAV".into());
        } else if t == 27 {
            self.units[g.u].motion = None;
        }
        if t == g.msg_at() {
            set(self, 1);
            self.sounds.push("SE08.WAV".into());
            self.sounds.push("SE13.WAV".into());
        }
        g.t += 1;
        if g.t >= g.end_at() {
            self.units[g.u].motion = None;
            self.gear_anim = None;
        } else {
            self.gear_anim = Some(g);
        }
        true
    }

    /// 쓰러졌는데 스크립트가 따로 처리하지 않은 부대를 퇴각시킴 (원작: 사건 → 기본 퇴각 FUN_004438a5).
    /// 반환: 걸리는 틱 (0 = 없음)
    fn leave_busy(&self) -> bool {
        // 공격·책략·콩주머니 연출이 끝나고 사건 검사까지 지난 뒤에만
        !self.strikes.is_empty()
            || self.dmg_win.is_some()
            || !self.dmg_queue.is_empty()
            || self.bean_anim.is_some()
            || !self.bean_queue.is_empty()
            || self.attack_target.is_some()
            || matches!(self.phase, Phase::Attack { .. } | Phase::Cast { .. } | Phase::Ai { stage: 2 | 3, .. })
    }

    /// 퇴각 대사를 할 장수 (원작 FUN_004438a5: 조조군 부대, 주요 장수 0..0x19 → IMSG 650+인물). 한 번만
    pub fn retire_speaker(&mut self) -> Option<usize> {
        if self.leave_busy() {
            return None;
        }
        let u = self.units.iter().find(|u| u.visible && u.hp <= 0 && u.leave.is_none() && u.side == Side::Player && u.person < 0x1A && !self.retire_said.contains(&u.person) && !self.no_retire_line.contains(&u.person))?;
        let p = u.person;
        self.retire_said.push(p);
        Some(p)
    }

    /// 원작 FUN_004438a5 처럼 한 부대씩: 화면 밖이면 그 부대가 보이게 옮기고 (FUN_00456ef0) SE16 + 깜빡임
    pub fn retreat_fallen(&mut self) -> u32 {
        if self.leave_busy() {
            return 0;
        }
        let Some(i) = (0..self.units.len()).find(|&i| self.units[i].visible && self.units[i].hp <= 0 && self.units[i].leave.is_none()) else { return 0 };
        let (x, y) = (self.units[i].x, self.units[i].y);
        if x * CELL < self.cam.0 || x * CELL + CELL > self.cam.0 + 640 || y * CELL < self.cam.1 + TOP_BAR || y * CELL + CELL > self.cam.1 + 480 {
            self.focus(x, y);
        }
        self.start_leave(i, 0)
    }

    /// 쓰러졌는데 아직 퇴각 연출 전인 부대가 있나 (그동안 차례를 넘기지 않음)
    pub fn fallen_pending(&self) -> bool {
        self.units.iter().any(|u| u.visible && u.hp <= 0 && u.leave.is_none()) || self.units.iter().any(|u| u.leave.is_some())
    }

    fn after_player_action(&mut self) {
        // 쓰러진 부대가 있으면 퇴각 연출이 끝난 뒤 update_player 첫머리에서 넘김
        if self.alive(Side::Player).all(|i| self.units[i].acted) && !self.fallen_pending() {
            self.end_player_turn();
        }
    }

    pub fn end_player_turn(&mut self) {
        self.phase = Phase::TurnBanner { t: 0, side: Side::Ally };
    }

    /// 컴퓨터 차례 한 단계. 반환: (사건 검사 필요, 차례 끝)
    /// 병과 (원작 FUN_00407bc0: 직업 < 0x27 이면 직업/3)
    fn class_of(&self, u: usize) -> u8 {
        let j = self.units[u].job;
        if j < 0x27 { j / 3 } else if j < 0x35 { j - 0x1A } else { 0x1B }
    }

    /// 부상 (원작 FUN_0043c2e4): 장수(인물 < 0xAE) HP ≤ 최대×2/5, 일반 병사 HP ≤ 최대/5
    fn injured(&self, u: usize) -> bool {
        let un = &self.units[u];
        un.hp > 0 && if un.person < 0xAE { un.hp * 5 <= un.max_hp * 2 } else { un.hp * 5 <= un.max_hp }
    }

    /// 원작 내부 AI 모드 (표 0x498bf8: 스크립트 0→3, 1→1, 2→2, 3·4→0, 5·6→4). 대상 장수가 없으면 1 (FUN_0043ce0c 머리).
    /// 자동 진행 시험의 조조군은 1
    fn ai_mode(&self, u: usize) -> u8 {
        let un = &self.units[u];
        if un.side == Side::Player {
            return 1;
        }
        let m = [3, 1, 2, 0, 0, 4, 4][(un.ai as usize).min(6)];
        if matches!(un.ai, 3 | 5) && !un.ai_person.is_some_and(|p| self.units.iter().any(|o| o.person == p && o.visible && o.hp > 0)) {
            return 1;
        }
        m
    }

    /// 이번 차례 행동 순서 (원작 FUN_0044fad1): 회복 지형 위 → 부상 → 책사 계열(풍수사 빼고) → 궁병·궁기병·포차 → 군주·기병류 → 나머지
    fn ai_order(&self, side: Side) -> Vec<usize> {
        let list: Vec<usize> = self.alive(side).collect();
        let rank = |u: usize| -> u8 {
            let c = self.class_of(u);
            let (x, y) = (self.units[u].x, self.units[u].y);
            if (0x12..=0x16).contains(&self.terr(x, y)) {
                0
            } else if self.injured(u) {
                1
            } else if matches!(c, 8 | 10 | 11 | 0x12..=0x14) {
                2
            } else if matches!(c, 2 | 4 | 5) {
                3
            } else if matches!(c, 0 | 3 | 0xB | 0xD | 0x11) {
                4
            } else {
                5
            }
        };
        let mut v = list;
        v.sort_by_key(|&u| (rank(u), u));
        v
    }

    /// 공격 대상 점수 (원작 FUN_0043abc0): 쓰러뜨림 80 / 피해 10% 미만이면 대상 HP 41% 미만 16·모드 1 이면 10·그 외 2 / 그 밖 16.
    /// 혼란 +8, 장수면 조조·첫 적 부대 +8 그 외 +4, 책사 계열은 75 미만이면 0, 그 칸이 대상의 반격 범위면 −1
    fn ai_attack_score(&self, u: usize, t: usize, c: (i32, i32), mode: u8) -> i32 {
        let tu = &self.units[t];
        let d = self.damage_base(u, t, c, false) as i32;
        let mut sc = if d >= tu.hp {
            80
        } else if d * 10 / tu.max_hp.max(1) == 0 {
            if tu.hp * 100 < tu.max_hp * 41 { 16 } else if mode == 1 { 10 } else { 2 }
        } else {
            16
        };
        if tu.status & status::CONFUSE != 0 {
            sc += 8;
        }
        if tu.person < 0xAE {
            let leader = self.units.iter().position(|o| o.side == Side::Enemy);
            sc += if tu.person == 0 || Some(t) == leader { 8 } else { 4 };
        }
        if matches!(self.class_of(u), 8..=11 | 0x12..=0x14) && sc < 75 {
            return 0;
        }
        // 대상이 그 칸을 칠 수 있으면 (반격) −1
        if sc > 1 && self.attack_cells(t, (tu.x, tu.y)).contains(&c) {
            sc -= 1;
        }
        sc
    }

    /// 책략 대상 점수 (원작 FUN_0043b74e). 이 목록 밖 책략은 AI 가 쓰지 않음
    fn ai_strat_score(&mut self, u: usize, sid: u8, from: (i32, i32), cell: (i32, i32)) -> i32 {
        let Some(st) = self.strat(sid).cloned() else { return 0 };
        let Some(t) = self.at(cell.0, cell.1) else { return 0 };
        let victims = {
            let save = (self.units[u].x, self.units[u].y);
            self.units[u].x = from.0;
            self.units[u].y = from.1;
            let v = self.strat_victims(u, sid, cell);
            self.units[u].x = save.0;
            self.units[u].y = save.1;
            v
        };
        if !victims.contains(&t) {
            return 0;
        }
        let others: Vec<usize> = victims.iter().copied().filter(|&o| o != t).collect();
        let tu = self.units[t].clone();
        let pct = |b: &Self, o: usize, d: i32| d * 10 / b.units[o].max_hp.max(1);
        let mut sc = match sid {
            0..=8 | 0xA..=0xD | 0xF..=0x14 | 0x21..=0x24 => {
                // 원작 FUN_00422aba: AI 는 자기 HP 가 가득 차 있으면 유혹(0x14)을 쓰지 않음
                if sid == 0x14 && self.units[u].hp >= self.units[u].max_hp {
                    return 0;
                }
                let pw = strategy::power(sid);
                let ok = (self.rand(100) as u32) < self.strat_rate_for(u, t, sid);
                let d = if ok { self.strat_damage_base(u, t, sid, pw, st.cat) as i32 } else { 0 };
                let mut sc = if d == 0 { 0 } else if d >= tu.hp { 76 } else if pct(self, t, d) >= 3 { 30 } else if pct(self, t, d) >= 1 { 10 } else { 1 };
                if sc > 0 {
                    match sid {
                        0x14 => {
                            if self.units[u].hp < self.units[u].max_hp {
                                sc += 5;
                            }
                            if self.injured(u) {
                                sc += 10;
                            }
                        }
                        0x21 | 0x22 if tu.hp * 10 >= tu.max_hp * 4 => sc += 8,
                        0x23 | 0x24 => sc += 10,
                        _ => {}
                    }
                    // 범위: 다른 대상마다 쓰러뜨림 +10, 10% 이상 +4, 다른 대상이 없으면 −4 (원작 FUN_0043af36)
                    if st.area > 0 {
                        if others.is_empty() {
                            sc -= 4;
                        }
                        for &o in &others {
                            let d = self.strat_damage_base(u, o, sid, pw, st.cat) as i32;
                            sc += if d >= self.units[o].hp { 10 } else if pct(self, o, d) >= 1 { 4 } else { 0 };
                        }
                    }
                }
                sc
            }
            0x16 => {
                if self.units[u].mp * 5 <= self.units[u].off.mp_max(&self.items) as i32 && tu.mp > 29 { 20 } else { 0 }
            }
            0x1F | 0x20 => {
                let mut sc = 0;
                if self.strat_rate_for(u, t, sid) > 34 {
                    sc = 15;
                    if tu.hp * 10 >= tu.max_hp * 8 {
                        sc = 30;
                    }
                    if st.area > 0 && others.is_empty() {
                        sc -= 4;
                    }
                }
                sc
            }
            0x25 => {
                if matches!(self.class_of(t), 8..=11 | 0x12..=0x14) && self.strat_rate_for(u, t, sid) > 59 {
                    if tu.hp * 10 >= tu.max_hp * 8 { 22 } else { 15 }
                } else {
                    0
                }
            }
            0x27 | 0x28 | 0x2B => {
                if self.injured(t) { [50, 55, 0, 0, 60][(sid - 0x27) as usize] } else { 0 }
            }
            0x29 | 0x2A => {
                if self.injured(t) {
                    50 + others.iter().filter(|&&o| self.units[o].hp * 10 < self.units[o].max_hp * 6).count() as i32 * 5
                } else {
                    0
                }
            }
            0x2C | 0x2D => {
                if tu.mp * 5 <= tu.off.mp_max(&self.items) as i32 && self.units[u].mp > 29 { 12 } else { 0 }
            }
            0x2E | 0x2F => {
                if tu.status == 0 {
                    0
                } else {
                    let m = self.ai_mode(t);
                    let mut sc = 5;
                    if tu.status & status::PARALYZE != 0 && !matches!(m, 2 | 3) {
                        sc += 25;
                    }
                    if tu.status & status::SEAL != 0 && matches!(self.class_of(t), 8..=11 | 0x12..=0x14) {
                        sc += 30;
                    }
                    if tu.status & status::CONFUSE != 0 {
                        sc += 35;
                    }
                    sc + others.iter().filter(|&&o| self.units[o].status != 0).count() as i32 * 3
                }
            }
            _ => 0,
        };
        // 자기 대상 장수면 +10
        if sc > 0 && self.units[u].ai_person == Some(tu.person) {
            sc += 10;
        }
        sc.clamp(0, 255)
    }

    /// 목표 칸에서 부대 u 까지의 역방향 이동 비용 지도 (원작 FUN_0043a4a8 표지 2: 적 칸 막힘, block_zoc 이면 적 ZOC 에서 확장 멈춤, 상한 0xFE)
    fn rev_cost_map(&self, u: usize, goal: (i32, i32), block_zoc: bool) -> Vec<i32> {
        let n = (self.cols * self.rows).max(0) as usize;
        let mut d = vec![0xFF; n];
        if goal.0 < 0 || goal.1 < 0 || goal.0 >= self.cols || goal.1 >= self.rows {
            return d;
        }
        let start = (self.units[u].x, self.units[u].y);
        if goal == start {
            d[(goal.1 * self.cols + goal.0) as usize] = 0;
            return d;
        }
        if self.move_cost_of(u, goal.0, goal.1).is_none() {
            return d;
        }
        let side = self.units[u].side;
        let mut q = VecDeque::new();
        d[(goal.1 * self.cols + goal.0) as usize] = 0;
        q.push_back(goal);
        while let Some((x, y)) = q.pop_front() {
            let c = d[(y * self.cols + x) as usize];
            if block_zoc && (x, y) != goal && self.zoc(u, x, y) {
                continue;
            }
            for (dx, dy) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= self.cols || ny >= self.rows {
                    continue;
                }
                let Some(step) = self.move_cost_of(u, nx, ny) else { continue };
                if let Some(o) = self.at(nx, ny) {
                    if self.units[o].side.hostile(side) {
                        continue;
                    }
                }
                let nc = c + step;
                let ni = (ny * self.cols + nx) as usize;
                if nc < 0xFF && nc < d[ni] {
                    d[ni] = nc;
                    q.push_back((nx, ny));
                }
            }
        }
        d
    }

    /// 목표 주변 점수 번지기 (원작 FUN_0043a318): 빈 칸이면 +val, val ≥ 11 이면 둘레 −10, < 11 이면 −1 (9 이상만, 경·중포차 0x0f·0x10 은 번지지 않음)
    fn add_goal_score(&self, base: &mut [i32], u: usize, pos: (i32, i32), val: i32) {
        if val < 9 || pos.0 < 0 || pos.1 < 0 || pos.0 >= self.cols || pos.1 >= self.rows {
            return;
        }
        let i = (pos.1 * self.cols + pos.0) as usize;
        let start = (self.units[u].x, self.units[u].y);
        if self.move_cost(self.units[u].job, pos.0, pos.1).is_some() && base[i] == 0 && (!self.occupied(pos.0, pos.1) || pos == start) {
            base[i] += val;
        }
        if (0x0F..=0x10).contains(&self.units[u].job) {
            return;
        }
        let next_val = if val < 11 { val - 1 } else { val - 10 };
        if next_val >= 9 {
            for (dx, dy) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
                self.add_goal_score(base, u, (pos.0 + dx, pos.1 + dy), next_val);
            }
        }
    }

    /// 목표 칸 쪽으로 이번 턴 이동력만큼 짚어 가 끝 칸에 점수를 줌 (원작 FUN_0043a4a8 표지 2 + FUN_00439fce 표지 1).
    /// 먼저 ZOC 포함 경로를 찾고, 막혔으면 ZOC 무시 경로를 찾음. 적·지형에 완전히 막혀 못 가면 false
    fn ai_approach_goal(&self, base: &mut [i32], u: usize, goal: (i32, i32), mp: i32) -> bool {
        let start = (self.units[u].x, self.units[u].y);
        let si = (start.1 * self.cols + start.0) as usize;
        let mut rev = self.rev_cost_map(u, goal, true);
        if rev[si] >= 0xFF {
            rev = self.rev_cost_map(u, goal, false);
        }
        if rev[si] >= 0xFF {
            return false;
        }
        let mut cur = start;
        let mut rem = mp;
        while cur != goal {
            let mut best_rc = rev[(cur.1 * self.cols + cur.0) as usize];
            let mut next = None;
            for (dx, dy) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
                let n = (cur.0 + dx, cur.1 + dy);
                if n.0 < 0 || n.1 < 0 || n.0 >= self.cols || n.1 >= self.rows {
                    continue;
                }
                if n != goal && self.zoc(u, n.0, n.1) {
                    continue;
                }
                let rc = rev[(n.1 * self.cols + n.0) as usize];
                if rc < best_rc {
                    if let Some(sc) = self.move_cost_of(u, n.0, n.1) {
                        if sc <= rem {
                            best_rc = rc;
                            next = Some((n, sc));
                        }
                    }
                }
            }
            match next {
                Some((n, sc)) => {
                    cur = n;
                    rem -= sc;
                }
                None => {
                    // 멈춘 칸에 다른 부대가 서 있으면 20 (둘레 4칸 +10, 그 둘레 +9) 으로 무리지어 전진 (원작 FUN_00439fce:333-338)
                    let v = if self.occupied(cur.0, cur.1) { 20 } else { 10 };
                    self.add_goal_score(base, u, cur, v);
                    break;
                }
            }
        }
        true
    }

    /// 모드 1: 이동 범위 밖일 때 칠 수 있는 칸이 가장 가까운 적을 찾아 다가감 (원작 FUN_0043c8b9 + FUN_0043c37a)
    fn ai_mode1_approach(&self, base: &mut [i32], u: usize, mp: i32, attackable: bool) {
        if attackable {
            return;
        }
        let side = self.units[u].side;
        let cols = self.cols;
        let n = (self.cols * self.rows).max(0) as usize;
        let mut atk_foe: Vec<Option<usize>> = vec![None; n];
        for e in 0..self.units.len() {
            if self.units[e].visible && self.units[e].hp > 0 && self.units[e].side.hostile(side) {
                let ep = (self.units[e].x, self.units[e].y);
                for c in self.attack_cells(u, ep) {
                    if c.0 >= 0 && c.1 >= 0 && c.0 < self.cols && c.1 < self.rows {
                        let slot = &mut atk_foe[(c.1 * cols + c.0) as usize];
                        if slot.is_none() {
                            *slot = Some(e);
                        }
                    }
                }
            }
        }
        let dist = self.cost_map_with(u, 0xFE, true);
        let mut order: Vec<(i32, i32, i32)> = Vec::new();
        for y in 0..self.rows {
            for x in 0..self.cols {
                let c = dist[(y * cols + x) as usize];
                if c < i32::MAX && atk_foe[(y * cols + x) as usize].is_some() {
                    order.push((c, y, x));
                }
            }
        }
        order.sort_unstable();
        let mut picked = order.first().and_then(|&(_, y, x)| atk_foe[(y * cols + x) as usize]);
        // 시험 자동 진행(조조군)에서 성문 등에 막혔을 때만 지형 거리 최소 적으로 보조 진행
        if picked.is_none() && side == Side::Player {
            let start = (self.units[u].x, self.units[u].y);
            let df = self.dist_field(self.units[u].job, start);
            picked = (0..self.units.len())
                .filter(|&o| self.units[o].visible && self.units[o].hp > 0 && self.units[o].side.hostile(side))
                .min_by_key(|&o| df[(self.units[o].y * cols + self.units[o].x) as usize]);
        }
        if let Some(e) = picked {
            let ep = (self.units[e].x, self.units[e].y);
            if !self.ai_approach_goal(base, u, ep, mp) && side == Side::Player {
                let reach: std::collections::HashSet<(i32, i32)> = self.reachable(u).into_iter().collect();
                if let Some(&best_c) = reach.iter().min_by_key(|&&c| (c.0 - ep.0).abs() + (c.1 - ep.1).abs()) {
                    self.add_goal_score(base, u, best_c, 10);
                }
            }
        }
    }

    /// 한 부대의 행동 정하기 (원작 FUN_0043ce0c → FUN_0043a4a8 표지 4 → FUN_0043c619). 반환: (갈 칸, 할 일)
    /// 칸 점수 = 바탕 (다가가기 끝 칸 +10·둘레 +9 / 막힌 끝 칸은 둘레 +10·그 둘레 +9, 사거리 안 대상 +20→둘레 +10·+9, 부상 회복 지형 +50)
    /// + max(공격, 책략) + 지형 점수(회복 지형 8, 그 외 지형효과/10−10) (+제자리·물리공격 없음 1). 이동 비용 순으로 더 큰 점수만 바꿈
    fn ai_decide(&mut self, u: usize) -> ((i32, i32), Option<AiPlan>) {
        let start = (self.units[u].x, self.units[u].y);
        let side = self.units[u].side;
        if self.units[u].status & status::CONFUSE != 0 || self.units[u].ai >= 7 {
            return (start, None);
        }
        let mut mode = self.ai_mode(u);
        let mp = self.unit_mp(u);
        let cols = self.cols;
        let idx = |c: (i32, i32)| (c.1 * cols + c.0) as usize;
        let cost = self.cost_map(u, false);
        let mut cells: Vec<(i32, i32)> = if mode == 2 { vec![start] } else { self.reachable(u) };
        cells.sort_by_key(|&c| (cost[idx(c)], c.1, c.0));
        let mut base = vec![0i32; (self.cols * self.rows).max(0) as usize];
        let attackable = cells.iter().any(|&c| !self.targets_from(u, c).is_empty());
        // 시험 자동 진행 (조조군): 목표 구역, 다친 조조는 싸우지 않음
        let zone_goal = if side == Side::Player {
            self.goal_zone.map(|(x1, y1, x2, y2)| (start.0.clamp(x1.min(x2), x1.max(x2)), start.1.clamp(y1.min(y2), y1.max(y2))))
        } else {
            None
        };
        let cao_rest = side == Side::Player && self.units[u].person == 0 && (self.units[u].hp * 2 < self.units[u].max_hp || zone_goal.is_some());
        // 따라가는 대상 장수의 목표 칸 (원작 DAT_004bd3b0: 대장의 도착 예정 칸은 부하가 밟아 막지 않게 0점 처리)
        let mut forbidden_cell: Option<(i32, i32)> = None;
        // 부상 후퇴 (원작 DAT_004bd39c&1, FUN_0043ce0c:728-767): 모드 2·4 및 첫 적 부대 제외, 회복 지형 +50, 대장 쪽으로
        let leader = if side == Side::Enemy {
            self.units.iter().position(|o| o.side == Side::Enemy)
        } else {
            self.units.iter().position(|o| o.person == 0 && o.side == Side::Player)
        };
        let retreat = side != Side::Player && self.injured(u) && !matches!(mode, 2 | 4) && leader != Some(u);
        if retreat {
            for &c in &cells {
                if (0x12..=0x16).contains(&self.terr(c.0, c.1)) {
                    base[idx(c)] += 50;
                }
            }
            match leader.filter(|&l| self.units[l].visible && self.units[l].hp > 0) {
                Some(l) => {
                    let lp = (self.units[l].x, self.units[l].y);
                    self.add_goal_score(&mut base, u, lp, 10);
                    if !self.ai_approach_goal(&mut base, u, lp, mp) {
                        self.ai_mode1_approach(&mut base, u, mp, attackable);
                    }
                }
                None => {
                    mode = 1;
                    self.ai_mode1_approach(&mut base, u, mp, attackable);
                }
            }
        } else {
            match mode {
                0 | 4 => {
                    let tp_unit = self.units[u].ai_person.and_then(|p| self.units.iter().position(|o| o.person == p && o.visible && o.hp > 0));
                    if let Some(tu) = tp_unit {
                        if matches!(self.ai_mode(tu), 0 | 4) {
                            forbidden_cell = self.units[tu].ai_target;
                        }
                    }
                    let goal = tp_unit.map(|tu| (self.units[tu].x, self.units[tu].y)).or(self.units[u].ai_target);
                    if let Some(g) = goal {
                        let tp_in_range = tp_unit.is_some_and(|tu| cells.iter().any(|&c| self.targets_from(u, c).contains(&tu)));
                        if tp_in_range {
                            self.add_goal_score(&mut base, u, g, 20);
                        } else {
                            self.add_goal_score(&mut base, u, g, 10);
                            if !self.ai_approach_goal(&mut base, u, g, mp) {
                                // 대상 장수·지점까지 적이나 성문에 막혀 갈 수 없으면 눈앞의 적부터 공격 (원작 FUN_0043ce0c:672)
                                self.ai_mode1_approach(&mut base, u, mp, attackable);
                            }
                        }
                    } else {
                        self.ai_mode1_approach(&mut base, u, mp, attackable);
                    }
                }
                1 => {
                    if let Some(z) = zone_goal {
                        self.add_goal_score(&mut base, u, z, 10);
                        if !self.ai_approach_goal(&mut base, u, z, mp) {
                            let reach: std::collections::HashSet<(i32, i32)> = cells.iter().copied().collect();
                            if let Some(&best_c) = reach.iter().min_by_key(|&&c| (c.0 - z.0).abs() + (c.1 - z.1).abs()) {
                                self.add_goal_score(&mut base, u, best_c, 10);
                            }
                        }
                    } else {
                        self.ai_mode1_approach(&mut base, u, mp, attackable);
                    }
                }
                // 3: 칠 적이 이동 범위 안에 없으면 제자리 (행동 없음)
                3 if !attackable => return (start, None),
                _ => {}
            }
        }
        let fight = mode != 4 && !cao_rest;
        let strats: Vec<u8> = if fight && self.units[u].status & status::SEAL == 0 {
            self.known_strategies(u).into_iter().filter(|&sid| self.strat_mp(u, sid) <= self.units[u].mp && self.strat_usable(u, sid)).collect()
        } else {
            Vec::new()
        };
        let mut best: Option<(i32, (i32, i32), Option<AiPlan>)> = None;
        for &c in &cells {
            let mut atk = (0, None);
            if fight {
                for t in self.targets_from(u, c) {
                    let sc = self.ai_attack_score(u, t, c, mode);
                    if sc > atk.0 {
                        atk = (sc, Some(t));
                    }
                }
            }
            let mut stg = (0, None);
            for &sid in &strats {
                let Some(st) = self.strat(sid).cloned() else { continue };
                let mut offs = Self::range_offsets(st.range);
                if (st.target == 1 && sid != 57) || st.range == 11 {
                    offs.push((0, 0));
                }
                for (dx, dy) in offs {
                    let cell = (c.0 + dx, c.1 + dy);
                    if cell.0 < 0 || cell.1 < 0 || cell.0 >= self.cols || cell.1 >= self.rows {
                        continue;
                    }
                    let sc = self.ai_strat_score(u, sid, c, cell);
                    if sc > stg.0 {
                        stg = (sc, Some((sid, cell)));
                    }
                }
            }
            let (act, plan) = if stg.0 > atk.0 { (stg.0, stg.1.map(|(s, x)| AiPlan::Strat(s, x))) } else { (atk.0, atk.1.map(AiPlan::Attack)) };
            let mut sc = base[idx(c)] + act;
            // 지형 점수 (원작 FUN_0043c5af): 회복 지형 0x12..=0x16 은 +8, 그 외는 max(0, 지형효과/10 − 10)
            if (0x12..=0x16).contains(&self.terr(c.0, c.1)) {
                sc += 8;
            } else {
                let eff = self.terrain_bonus(self.units[u].job, c.0, c.1) / 10;
                if eff > 10 {
                    sc += eff - 10;
                }
            }
            if c == start && atk.0 == 0 {
                sc += 1;
            }
            if forbidden_cell == Some(c) {
                sc = 0;
            }
            let sc = sc.min(255);
            if sc > 0 && best.as_ref().is_none_or(|b| sc > b.0) {
                best = Some((sc, c, plan));
            }
        }
        match best {
            Some((_, c, plan)) => (c, plan),
            None => (start, None),
        }
    }

    pub fn reset_ai_order(&mut self) {
        self.ai_order_side = None;
        self.ai_dirty = false;
    }

    pub fn update_ai(&mut self) -> (bool, bool) {
        let Phase::Ai { side, mut idx, stage } = self.phase.clone() else { return (false, false) };
        // 행동 순서는 차례 처음에 매기고, 도중에 등장·증원·AI 변경·회귀가 있으면 다시 매김 (원작 FUN_004508a8 → FUN_0044fad1)
        if stage == 0 && (self.ai_order_side != Some(side) || self.ai_dirty) {
            self.ai_order = self.ai_order(side);
            self.ai_order_side = Some(side);
            self.ai_dirty = false;
            idx = 0;
            self.phase = Phase::Ai { side, idx, stage: 0 };
        }
        if stage == 0 {
            while let Some(&u) = self.ai_order.get(idx) {
                if self.units[u].visible && self.units[u].hp > 0 && self.units[u].side == side && !self.units[u].acted && self.units[u].ai != 7 {
                    break;
                }
                idx += 1;
            }
            self.phase = Phase::Ai { side, idx, stage: 0 };
        }
        let Some(&u) = self.ai_order.get(idx) else {
            self.ai_order_side = None;
            return (false, true);
        };
        match stage {
            0 => {
                let (dest, plan) = self.ai_decide(u);
                self.ai_plan = plan;
                let p = self.route(u, dest, false);
                self.units[u].path = p;
                if self.units[u].x * CELL < self.cam.0 || self.units[u].x * CELL > self.cam.0 + 592 || self.units[u].y * CELL < self.cam.1 || self.units[u].y * CELL > self.cam.1 + 432 {
                    let (x, y) = (self.units[u].x, self.units[u].y);
                    self.focus(x, y);
                }
                self.phase = Phase::Ai { side, idx, stage: 1 };
            }
            1 => {
                if self.units[u].path.is_empty() {
                    let (x, y) = (self.units[u].x, self.units[u].y);
                    match self.ai_plan.take() {
                        Some(AiPlan::Strat(sid, cell)) if !self.strat_victims(u, sid, cell).is_empty() => {
                            self.cast_t = 0;
                            self.phase = Phase::Ai { side, idx, stage: 3 };
                            self.ai_plan = Some(AiPlan::Strat(sid, cell));
                        }
                        other => {
                            // 지점 도착 → 범위 안만 공격 (원작 FUN_004423b3: 모드 3 = 스크립트 0)
                            if matches!(self.units[u].ai, 4 | 6) && self.units[u].ai_target == Some((x, y)) {
                                self.units[u].ai = 0;
                            }
                            // 정한 대상이 범위 안에 없으면 행동하지 않음 (원작 FUN_0043cbeb)
                            let t = match other {
                                Some(AiPlan::Attack(t)) if self.targets_from(u, (x, y)).contains(&t) => Some(t),
                                _ => None,
                            };
                            match t {
                                Some(t) if self.units[u].status & status::CONFUSE == 0 => {
                                    self.phase = Phase::Ai { side, idx, stage: 2 };
                                    self.attack_target = Some((t, 0));
                                }
                                _ => {
                                    self.units[u].acted = true;
                    self.phase = Phase::Ai { side, idx: idx + 1, stage: 0 };
                                    return (true, false);
                                }
                            }
                        }
                    }
                }
            }
            3 => {
                let Some(AiPlan::Strat(sid, cell)) = self.ai_plan.clone() else {
                    self.units[u].acted = true;
                    self.phase = Phase::Ai { side, idx: idx + 1, stage: 0 };
                    return (true, false);
                };
                let t = self.cast_t;
                self.cast_t += 1;
                if self.cast_step(u, sid, cell, t) {
                    self.ai_plan = None;
                    self.units[u].acted = true;
                    self.phase = Phase::Ai { side, idx: idx + 1, stage: 0 };
                    return (true, false);
                }
            }
            _ => {
                let Some((t, tt)) = self.attack_target else {
                    self.units[u].acted = true;
                    self.phase = Phase::Ai { side, idx: idx + 1, stage: 0 };
                    return (true, false);
                };
                let done = self.attack_step(u, t, tt);
                self.attack_target = Some((t, tt + 1));
                if done {
                    self.attack_target = None;
                    self.units[u].acted = true;
                    self.phase = Phase::Ai { side, idx: idx + 1, stage: 0 };
                    return (true, false);
                }
            }
        }
        (false, false)
    }

    pub fn render(&mut self, scr: &mut Screen, font: Option<&Font>, tick: u32) {
        self.pal_cache = scr.pal;
        scr.clear(0);
        if let Some(m) = &self.title_mask {
            // 원작 FUN_0044f0xx: 위 0x38 줄 아래 영역 (0,56)-(640,480) 가운데, 64px 글자 세 겹 (0x18 +2, 0x15 +1, 맨 위)
            scr.big_text(m, 320 - m.w / 2, 268 - m.h / 2, &[(2, 0x18), (1, 0x15), (0, 0x12)]);
            return;
        }
        if let Some(m) = &self.map {
            scr.blit_rect(m, self.cam.0, self.cam.1, 640, 480, 0, 0, None);
        }
        // 겹침 그림 (원작 FUN_00454724: 불 4장, 짚더미·타는 짚더미 2장씩)
        if self.mark_tiles.len() >= 8 {
            for (i, &k) in self.overlay.iter().enumerate() {
                let idx = match k {
                    0 => (tick / 4 % 4) as usize,
                    1 => 4 + (tick / 8 % 2) as usize,
                    2 => 6 + (tick / 4 % 2) as usize,
                    _ => continue,
                };
                let (x, y) = (i as i32 % self.cols, i as i32 / self.cols);
                scr.blit(&self.mark_tiles[idx], x * CELL - self.cam.0, y * CELL - self.cam.1, Some(0));
            }
        }
        // 목표 구역 (깜빡이는 노란 테두리)
        if let Some((x1, y1, x2, y2)) = self.goal_zone {
            if (tick / 15) % 2 == 0 {
                let c = self.col[5];
                for y in y1..=y2 {
                    for x in x1..=x2 {
                        let (sx, sy) = (x * CELL - self.cam.0, y * CELL - self.cam.1);
                        scr.fill(sx + 2, sy + 2, CELL - 4, 2, c);
                        scr.fill(sx + 2, sy + CELL - 4, CELL - 4, 2, c);
                        scr.fill(sx + 2, sy + 2, 2, CELL - 4, c);
                        scr.fill(sx + CELL - 4, sy + 2, 2, CELL - 4, c);
                    }
                }
            }
        }
        // 범위 표시 (점무늬)
        let (cells, col): (Vec<(i32, i32)>, u8) = match &self.phase {
            Phase::Selected { cells, .. } => (cells.clone(), self.col[0]),
            // 원작 FUN_0045416f: 조작할 수 있는 아군 0x3C, 그 밖 (적·우군·행동 끝) 0x5A
            Phase::Peek { unit, cells } => (cells.clone(), if self.units[*unit].side == Side::Player { self.col[0] } else { 0x5A }),
            Phase::Targeting { cells, .. } | Phase::StratTarget { cells, .. } => (cells.clone(), self.col[1]),
            Phase::ToolTarget { cells, .. } => (cells.clone(), self.col[0]),
            Phase::Cast { .. } if self.fx.is_none() => (self.cast_fx.clone(), self.col[5]),
            _ => (Vec::new(), 0),
        };
        // 원작은 한 칸 걸러 점을 찍는 바둑판 (FUN_00453d9d). 폰에서 정수배가 아니게 늘이면 점이 뭉개져 통으로 보이므로,
        // 원래 크기 화면에서 눈에 보이는 대로 바탕과 반반 섞음 (화면을 RGBA 로 바꿀 때, 위에 그린 부대는 그대로)
        for (x, y) in cells {
            let (sx, sy) = (x * CELL - self.cam.0, y * CELL - self.cam.1);
            for yy in sy.max(0)..(sy + CELL).min(480) {
                for xx in sx.max(0)..(sx + CELL).min(640) {
                    let i = yy as usize * 640 + xx as usize;
                    scr.glaze.push((i as u32, scr.px[i], col));
                }
            }
        }
        // 부대를 고르면 지금 자리에서 공격할 수 있는 칸에 빨간 테두리 칸 (원작 FUN_0043f6xx → FUN_004559bc(자리, 공격 범위 종류),
        // 맵 그리기 FUN_0045416f 에서 DAT_004b9c20 칸마다 MARK 0xCC0 48×48)
        if let Phase::Selected { unit, .. } | Phase::Peek { unit, .. } = &self.phase {
            let u = &self.units[*unit];
            for (x, y) in self.attack_cells(*unit, (u.x, u.y)) {
                self.mark_pic(scr, 0xCC0, 48, 48, x * CELL - self.cam.0, y * CELL - self.cam.1);
            }
        }
        // 책략 대상 고르기: 커서 칸의 효과 범위를 빨간 테두리 칸으로 (원작은 사거리·범위 그림 HITAREA/EFFAREA)
        if let (Phase::StratTarget { unit, sid, .. }, Some(c)) = (&self.phase, self.strat_aim) {
            for (x, y) in self.strat_area_cells(*unit, *sid, c) {
                self.mark_pic(scr, 0xCC0, 48, 48, x * CELL - self.cam.0, y * CELL - self.cam.1);
            }
        }
        // 전투 시작 전 배치 가능 자리·고정 자리·원군 자리 표시
        if !self.deploy_slots.is_empty() {
            let c_tint = 9u8; // 하늘색 반투명 바탕 (고정 시스템 팔레트 [166,202,240])
            let c_free = 254u8; // 선명한 하늘색 테두리 ([0,255,255])
            let c_fix = 251u8; // 선명한 노란색 고정 테두리 ([255,255,0])
            let c_sel = 250u8; // 선명한 연두색 선택 테두리 ([0,255,0])
            let pulse = ((tick / 10) & 1) == 0;
            for (idx, s) in self.deploy_slots.iter().enumerate() {
                let (sx, sy) = (s.x * CELL - self.cam.0, s.y * CELL - self.cam.1);
                if sx <= -CELL || sx >= 640 || sy <= -CELL || sy >= 480 {
                    continue;
                }
                if !s.fixed {
                    let tc = if self.deploy_sel == Some(idx) { c_sel } else { c_tint };
                    for yy in (sy + 2).max(0)..(sy + CELL - 2).min(480) {
                        for xx in (sx + 2).max(0)..(sx + CELL - 2).min(640) {
                            if ((xx + yy) & 1) == 0 || self.deploy_sel == Some(idx) {
                                let pi = yy as usize * 640 + xx as usize;
                                scr.glaze.push((pi as u32, scr.px[pi], tc));
                            }
                        }
                    }
                }
                // 숨겨진 원군·복병 자리 부대 미리 보기 (반투명)
                if s.hidden {
                    if let Some(u) = s.cur_person.and_then(|p| self.unit_of(p)) {
                        if let Some(sp) = &self.units[u].sprite {
                            let step = ((tick / 16) % 2) as usize;
                            let (fr, fl) = match s.dir {
                                0 => (step, false),
                                1 => (2 + step, false),
                                2 => (4 + step, false),
                                _ => (4 + step, true),
                            };
                            for yy in 0..48i32 {
                                for xx in 0..48i32 {
                                    let sxp = if fl { 47 - xx } else { xx };
                                    let c = sp.px.get(((fr as i32 * 48 + yy) * 48 + sxp) as usize).copied().unwrap_or(0);
                                    if c != 0 && sx + xx >= 0 && sx + xx < 640 && sy + yy >= 0 && sy + yy < 480 {
                                        let pi = (sy + yy) as usize * 640 + (sx + xx) as usize;
                                        scr.glaze.push((pi as u32, scr.px[pi], c));
                                    }
                                }
                            }
                        }
                    }
                }
                let bc = if self.deploy_sel == Some(idx) {
                    if pulse { 0x12 } else { c_sel }
                } else if s.fixed {
                    c_fix
                } else {
                    c_free
                };
                let bw = if self.deploy_sel == Some(idx) { 3 } else { 2 };
                scr.fill(sx, sy, CELL, bw, bc);
                scr.fill(sx, sy + CELL - bw, CELL, bw, bc);
                scr.fill(sx, sy, bw, CELL, bc);
                scr.fill(sx + CELL - bw, sy, bw, CELL, bc);
            }
        }
        // 색 바꾸기 표 (원작 FUN_00432a30 어둡게: 각 채널 −4 / FUN_00432aee 독: 빨강·파랑 −6, 초록 그대로; 4비트 단위)
        let tint = |pal: &crate::palette::Palette, dr: u8, dg: u8, db: u8| -> Vec<u8> {
            (0..256usize)
                .map(|c| {
                    if c == 0 {
                        return 0u8;
                    }
                    let q = pal[c];
                    crate::palette::nearest(pal, [q[0].saturating_sub(dr * 16), q[1].saturating_sub(dg * 16), q[2].saturating_sub(db * 16)])
                })
                .collect()
        };
        let dark_lut = tint(&scr.pal, 4, 4, 4);
        let poison_lut = tint(&scr.pal, 6, 0, 6);
        let mut icons_at: Vec<(i32, i32, u8)> = Vec::new();
        // 부대
        let mut order: Vec<usize> = (0..self.units.len()).filter(|&i| self.units[i].visible).collect();
        order.sort_by(|&a, &b| self.units[a].py.partial_cmp(&self.units[b].py).unwrap_or(std::cmp::Ordering::Equal));
        for i in order {
            let u = &self.units[i];
            let Some(sp) = &u.sprite else { continue };
            if u.fade < 16 && (tick / 2) % 2 == 0 {
                continue;
            }
            // 떠나는 연출
            let mut sink = 0;
            let mut dissolve = 0;
            let mut whiten = 0u8;
            if let Some((k, t)) = u.leave {
                // 원작 단위로 (1/20 초)
                let n = t * 2 / 3;
                match k {
                    0 if (n / 3) % 2 == 0 => continue,
                    1 if n >= 4 => sink = ((n - 4) * 4).min(48) as i32,
                    2 if n < 24 => {
                        if (n / 3) % 2 == 0 {
                            continue;
                        }
                    }
                    2 if n < 36 => {
                        if (n - 24) % 2 == 0 {
                            continue;
                        }
                    }
                    2 if n < 52 => whiten = ((n - 36) / 2 + 1) as u8,
                    2 => dissolve = (n - 52) as i32 + 1,
                    _ => {}
                }
            }
            // 승급: 앉은 그림 (UNIT_SPC 넷째) 을 밝게 (원작 FUN_00432970) — 앞 16단위 n/2+1, 뒤 16단위 (16−n)/2
            if let Phase::Promote { target, t, .. } = self.phase {
                if i == target && (PROMO_SPIN..PROMO_END).contains(&t) {
                    let n = (t - PROMO_SPIN) * 2 / 3;
                    let lv = if n < 16 { n / 2 + 1 } else { (32 - n.min(32)) / 2 } as u8;
                    let lut: Vec<u8> = (0..256usize)
                        .map(|c| {
                            let q = scr.pal[c];
                            let f = |v: u8| ((v / 16 + lv).min(15)) * 17;
                            if c == 0 { 0 } else { crate::palette::nearest(&scr.pal, [f(q[0]), f(q[1]), f(q[2])]) }
                        })
                        .collect();
                    let (sx, sy) = (u.px as i32 - self.cam.0, u.py as i32 - self.cam.1);
                    if let Some(spc) = &u.spc {
                        for yy in 0..48usize {
                            for xx in 0..48usize {
                                let c = spc.px.get(4 * 2304 + yy * 48 + xx).copied().unwrap_or(0);
                                if c != 0 {
                                    scr.fill(sx + xx as i32, sy + yy as i32, 1, 1, lut[c as usize]);
                                }
                            }
                        }
                    }
                    continue;
                }
            }
            // 사망 하얘짐 (원작 FUN_00432970: 4비트 채널 + n)
            let white_lut: Vec<u8> = if whiten > 0 {
                (0..256usize)
                    .map(|c| {
                        let q = scr.pal[c];
                        let f = |v: u8| ((v / 16 + whiten).min(15)) * 17;
                        if c == 0 { 0 } else { crate::palette::nearest(&scr.pal, [f(q[0]), f(q[1]), f(q[2])]) }
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let walking = !u.path.is_empty();
            // 걷는 그림: 원작은 칸의 앞 24px 는 첫 장, 뒤 24px 는 둘째 장 (FUN_00444170)
            let step = if walking {
                let rem = u.path.front().map_or(0.0, |&(nx, ny)| ((nx * CELL) as f32 - u.px).abs() + ((ny * CELL) as f32 - u.py).abs());
                if rem > 24.0 { 0 } else { 1 }
            } else {
                ((tick / 16) % 2) as i32
            };
            let (frame, flip) = match u.pose {
                Some(9) => (9 + step, false),
                Some(6) => (6 + (u.dir.min(2)) as i32, u.dir == 3),
                _ => match u.dir {
                    0 => (step, false),
                    1 => (2 + step, false),
                    2 => (4 + step, false),
                    _ => (4 + step, true),
                },
            };
            // 지친 모습 (원작 FUN_004422bb: HP < 최대 HP/5 — 공격 중 잠깐 켜지는 표지 0x20 은 공격 연출 몫)
            let frame = if u.hp > 0 && u.hp < u.max_hp / 5 && u.pose.is_none() && !walking { 9 + step } else { frame };
            // 사망: 무릎 꿇은 그림 (원작 UNIT_MOV +0x5100)
            let frame = if matches!(u.leave, Some((2, _))) { 9 } else { frame };
            let (mut sx, mut sy) = (u.px as i32 - self.cam.0, u.py as i32 - self.cam.1);
            // 맞는 순간 (주 대상 20..23틱, 광역 주변 대상은 4틱 간격) 공격 반대쪽으로 밀림: 막기 8px, 맞음 4px (회심 8px), 맞으면 하얗게 (FUN_00432970 +12)
            let mut hit_white = false;
            if let Some(strike) = self.strikes.front() {
                if strike.attacker != i && matches!(u.pose, Some(2) | Some(9)) {
                    if let Some((k_idx, hit)) = strike.targets.iter().enumerate().find(|(_, h)| h.target == i) {
                        let hit_st = 20 + (k_idx as u32) * 4;
                        if (hit_st..hit_st + 3).contains(&self.strike_t) {
                            let hurt = u.pose == Some(9);
                            let is_crit = strike.crit && k_idx == 0;
                            let k = if hurt { if is_crit { 8 } else { 4 } } else { 8 };
                            match u.dir {
                                0 => sy -= k,
                                1 => sy += k,
                                2 => sx += k,
                                _ => sx -= k,
                            }
                            hit_white = hurt && hit.dmg.is_some_and(|v| v > 0);
                        }
                    }
                }
            }
            // 행동 끝 = 어둡게 (진영·차례 상관없이, 그 진영 차례가 다시 올 때까지), 독 = 4틱 중 2틱 초록빛 (원작 FUN_00440c8f)
            let lut_dark = u.acted && u.hp > 0;
            let lut_poison = u.status & status::POISON != 0 && (tick / 4) % 4 > 1;
            let reveal = u.appear.map_or(48, |t| (((t * 2 / 3) + 1) * 4).min(48) as i32);
            // 수전 선박·지형 가림 (원작 FUN_0045335c): 부대 중심 칸이 대하(13)면 선체 마스크로 하반신을 가리고 그 위에 4방향 선박(MARK.E5)을 겹쳐 그림
            let tx = (u.px as i32 + 24).div_euclid(CELL);
            let ty = (u.py as i32 + 24).div_euclid(CELL);
            let terr_here = self.terr(tx, ty);
            let wave = ((tick / 16) & 1) as usize;
            let eff_dir = match (u.motion, u.pose, u.leave) {
                (Some((12, mst)), None, None | Some((0, _))) => [0u8, 2, 1, 3, 0][((self.anim_tick.wrapping_sub(mst) / 3) as usize).min(4)],
                (Some((11, mst)), None, None | Some((0, _))) => {
                    let e = self.anim_tick.wrapping_sub(mst);
                    if e < 27 { [0u8, 2, 1, 3][((e / 3) % 4) as usize] } else { u.dir }
                }
                _ => u.dir,
            };
            let blit_unit = |scr: &mut Screen, sp_px: &[u8], sz: i32, fr: usize, dx: i32, dy: i32, fl: bool, ov_lut: Option<&[u8]>| {
                let (mo, mflip) = if sz == 64 {
                    match terr_here {
                        13 => match eff_dir {
                            0 => (Some(0x12DC0 + wave * 0x1000), false),
                            1 => (Some(0x14DC0 + wave * 0x1000), false),
                            2 => (Some(0x16DC0 + wave * 0x1000), false),
                            _ => (Some(0x16DC0 + wave * 0x1000), true),
                        },
                        9 | 10 => (Some(0x4BC0), false),
                        2 => (Some(0x5BC0), false),
                        1 => (Some(0x6BC0), false),
                        7 => (Some(0x7BC0), false),
                        _ => (None, false),
                    }
                } else {
                    match terr_here {
                        13 => match eff_dir {
                            0 => (Some(0xF7C0 + wave * 0x900), false),
                            1 => (Some(0x109C0 + wave * 0x900), false),
                            2 => (Some(0x11BC0 + wave * 0x900), false),
                            _ => (Some(0x11BC0 + wave * 0x900), true),
                        },
                        9 | 10 => (Some(0x27C0), false),
                        2 => (Some(0x30C0), false),
                        1 => (Some(0x39C0), false),
                        7 => (Some(0x42C0), false),
                        _ => (None, false),
                    }
                };
                let mlen = (sz * sz) as usize;
                let mask = mo.and_then(|o| self.mark.get(o..o + mlen));
                let pad = (sz - 48) / 2;
                for yy in 0..sz {
                    let y48 = yy - pad;
                    if (sink > 0 && y48 >= 48 - sink) || (u.appear.is_some() && y48 >= reveal) {
                        continue;
                    }
                    for xx in 0..sz {
                        let mx = if mflip { sz - 1 - xx } else { xx };
                        if mask.is_some_and(|m| m[(yy * sz + mx) as usize] != 0) {
                            continue;
                        }
                        if dissolve > 0 && ((xx * 7 + yy * 13) % 16) < dissolve {
                            continue;
                        }
                        let sxp = if fl { sz - 1 - xx } else { xx };
                        let c = sp_px.get(((fr as i32 * sz + yy) * sz + sxp) as usize).copied().unwrap_or(0);
                        if c != 0 {
                            let c = if let Some(ov) = ov_lut {
                                ov[c as usize]
                            } else if !white_lut.is_empty() {
                                white_lut[c as usize]
                            } else if lut_dark {
                                dark_lut[c as usize]
                            } else if lut_poison {
                                poison_lut[c as usize]
                            } else {
                                c
                            };
                            scr.fill(dx + xx, dy + yy, 1, 1, c);
                        }
                    }
                }
            };
            let mut flash_lut: Option<Vec<u8>> = None;
            // 공격 동작 (UNIT_ATK) · 맞음 (UNIT_SPC 3) — 콩주머니 사용 연출 중에는 정면 자세 유지
            let striking = self.bean_anim.is_none() && self.strikes.front().is_some_and(|s| s.attacker == i && self.strike_t > 0);
            if let (Some(6), true, Some(atk)) = (u.pose, striking, &u.atk) {
                let base = match u.dir {
                    0 => 0,
                    1 => 4,
                    _ => 8,
                };
                // 원작 FUN_00404849: 단위 0..11 첫 장 (활·궁기병은 8.. 둘째 장), 12 둘째, 13 셋째, 14.. 넷째
                let bow = matches!(self.group(i), 2 | 4);
                let k = base
                    + match self.strike_t * 2 / 3 {
                        0..=7 => 0,
                        8..=11 => bow as usize,
                        12 => 1,
                        13 => 2,
                        _ => 3,
                    };
                if let Some(c) = self.charge {
                    // 기 모으기: 4비트 채널 + (단위/2 + 1) 로 밝게 (FUN_00432970)
                    let lv = ((c * 2 / 3) / 2 + 1).min(3) as u8;
                    let lut: Vec<u8> = (0..256usize).map(|q| { let p = scr.pal[q]; let f = |v: u8| ((v / 16 + lv).min(15)) * 17; if q == 0 { 0 } else { crate::palette::nearest(&scr.pal, [f(p[0]), f(p[1]), f(p[2])]) } }).collect();
                    blit_unit(scr, &atk.px, 64, k, sx - 8, sy - 8, u.dir == 3, Some(&lut));
                    flash_lut = Some(lut);
                } else {
                    blit_unit(scr, &atk.px, 64, k, sx - 8, sy - 8, u.dir == 3, None);
                }
            } else if let (Some(9), Some(spc), true) = (u.pose, &u.spc, hit_white) {
                // 맞는 순간 하얗게
                let lut: Vec<u8> = (0..256usize).map(|c| { let q = scr.pal[c]; let f = |v: u8| ((v / 16 + 12).min(15)) * 17; if c == 0 { 0 } else { crate::palette::nearest(&scr.pal, [f(q[0]), f(q[1]), f(q[2])]) } }).collect();
                blit_unit(scr, &spc.px, 48, 3, sx, sy, u.dir == 3, Some(&lut));
                flash_lut = Some(lut);
            } else if let (Some(9), Some(spc)) = (u.pose, &u.spc) {
                blit_unit(scr, &spc.px, 48, 3, sx, sy, u.dir == 3, None);
            } else if let (Some(2), Some(spc)) = (u.pose, &u.spc) {
                // 막기 (UNIT_SPC 0 아래 · 1 위 · 2 옆)
                let k = match u.dir {
                    0 => 0,
                    1 => 1,
                    _ => 2,
                };
                blit_unit(scr, &spc.px, 48, k, sx, sy, u.dir == 3, None);
            } else if let (Some((m, _)), None, None | Some((0, _))) = (u.motion, u.pose, u.leave) {
                // 스크립트 동작 (원작 FUN_0045976f): 1 승리 SPC4, 2 방어 SPC0-2, 3·10 맞음 SPC3, 4 무릎 MOV9,
                // 5 공격 준비 ATK 첫 장, 6·7 공격 ATK, 8 옆걸음 MOV4-5, 9 지침 MOV9-10, 11 옆 서기 MOV8
                let flip = u.dir == 3;
                let dir_k = match u.dir {
                    0 => 0,
                    1 => 1,
                    _ => 2,
                };
                match m {
                    1 | 2 | 3 | 10 => {
                        if let Some(spc) = &u.spc {
                            let k = match m {
                                1 => 4,
                                2 => dir_k,
                                _ => 3,
                            };
                            blit_unit(scr, &spc.px, 48, k, sx, sy, flip && (m != 1), None);
                        }
                    }
                    5 | 6 | 7 => {
                        if let Some(atk) = &u.atk {
                            let base = dir_k * 4;
                            let k = if m == 5 { base } else { base + ((tick / 4) % 4) as usize };
                            blit_unit(scr, &atk.px, 64, k, sx - 8, sy - 8, flip, None);
                        }
                    }
                    _ => {
                        if m == 12 {
                            // 짧게 돌기 (원작 FUN_0045976f 12): 아래 6 · 옆 8 · 위 7 · 옆 8 뒤집기 · 아래 6 을 2단위씩
                            let e = self.anim_tick.wrapping_sub(u.motion.map_or(0, |m| m.1));
                            let (k, fl) = [(6, false), (8, false), (7, false), (8, true), (6, false)][((e / 3) as usize).min(4)];
                            blit_unit(scr, &sp.px, 48, k, sx, sy, fl, None);
                        } else if m == 11 {
                            // 레벨업 돌기 (원작 FUN_0045976f 11): 아래 6 · 옆 8 · 위 7 · 옆 8 뒤집기 를 2틱씩 9번, 그다음 승리 자세 SPC4
                            let e = self.anim_tick.wrapping_sub(u.motion.map_or(0, |m| m.1));
                            if e < 27 {
                                let (k, fl) = [(6, false), (8, false), (7, false), (8, true)][((e / 3) % 4) as usize];
                                blit_unit(scr, &sp.px, 48, k, sx, sy, fl, None);
                            } else if let Some(spc) = &u.spc {
                                blit_unit(scr, &spc.px, 48, 4, sx, sy, false, None);
                            }
                        } else {
                            let k = match m {
                                4 => 9,
                                8 => 4 + ((tick / 4) % 2) as usize,
                                9 => 9 + ((tick / 8) % 2) as usize,
                                _ => 8,
                            };
                            blit_unit(scr, &sp.px, 48, k, sx, sy, m == 8 && flip, None);
                        }
                    }
                }
            } else {
                blit_unit(scr, &sp.px, 48, frame as usize, sx, sy, flip, None);
            }
            // 대하(13) 위에서는 부대 위에 48×48 목선(MARK.E5 0xC1C0·0xD3C0·0xE5C0, 물결 2프레임)을 덧그림 (원작 FUN_0045335c)
            if terr_here == 13 {
                let (bo, bflip) = match eff_dir {
                    0 => (0xC1C0 + wave * 0x900, false),
                    1 => (0xD3C0 + wave * 0x900, false),
                    2 => (0xE5C0 + wave * 0x900, false),
                    _ => (0xE5C0 + wave * 0x900, true),
                };
                if let Some(boat) = self.mark.get(bo..bo + 2304) {
                    for yy in 0..48i32 {
                        if (sink > 0 && yy >= 48 - sink) || (u.appear.is_some() && yy >= reveal) {
                            continue;
                        }
                        for xx in 0..48i32 {
                            if dissolve > 0 && ((xx * 7 + yy * 13) % 16) < dissolve {
                                continue;
                            }
                            let bx = if bflip { 47 - xx } else { xx };
                            let c = boat[(yy * 48 + bx) as usize];
                            if c != 0 {
                                let c = if let Some(ov) = flash_lut.as_deref() {
                                    ov[c as usize]
                                } else if !white_lut.is_empty() {
                                    white_lut[c as usize]
                                } else if lut_dark {
                                    dark_lut[c as usize]
                                } else {
                                    c
                                };
                                scr.fill(sx + xx, sy + yy, 1, 1, c);
                            }
                        }
                    }
                }
            }
            if u.status & (status::CONFUSE | status::SEAL | status::PARALYZE) != 0 {
                icons_at.push((sx, sy, u.status));
            }
        }
        // 상태 아이콘 16×16 (원작 FUN_00440c8f: 혼란 0x19FC0, 봉책 0x1A0C0, 포박 0x1A1C0) — 머리 위, 번갈아 좌우
        let blink = (tick / 16) as usize;
        for (sx, sy, st) in icons_at {
            let list: Vec<usize> = [(status::CONFUSE, 0x19FC0usize), (status::SEAL, 0x1A0C0), (status::PARALYZE, 0x1A1C0)]
                .into_iter()
                .filter(|(b, _)| st & b != 0)
                .map(|x| x.1)
                .collect();
            let k = blink % list.len();
            let x = if list.len() == 1 { sx + 4 + (blink & 1) as i32 * 24 } else if k & 1 == 0 { sx + 28 } else { sx + 4 };
            self.mark_pic(scr, list[k], 16, 16, x, sy);
        }
        // 커서 (턴 시작 회복 대상 장수는 깜빡이지 않고 계속 강조)
        let (cx, cy) = (self.cursor.0 * CELL - self.cam.0, self.cursor.1 * CELL - self.cam.1);
        if (tick / 8) % 2 == 0 || self.dmg_win.as_ref().is_some_and(|w| w.slow) {
            scr.fill(cx, cy, 48, 2, 18);
            scr.fill(cx, cy + 46, 48, 2, 18);
            scr.fill(cx, cy, 2, 48, 18);
            scr.fill(cx + 46, cy, 2, 48, 18);
        }
        // 아이템 얻기: 부대 칸 (+8, +7) 에서 한 단위에 1px 씩 8단위 떠오른 뒤 머묾 (원작 FUN_0045b8fb)
        if let (Some((u, _, t)), Some(pic)) = (self.item_rise, &self.item_pic) {
            let k = ((t * 2 / 3) as i32).min(7);
            let (sx, sy) = (self.units[u].px as i32 - self.cam.0 + 8, self.units[u].py as i32 - self.cam.1 + 7 - k);
            scr.blit(pic, sx, sy, Some(0));
        }
        // 도구 쓰기 / 콩주머니 자동 사용: 아이템 그림 (들기: 부대 앞 / 머리 위 / 상대에게 스며듦 — 원작 FUN_0043230a 16단계)
        if let (Phase::ToolUse { unit, target, t, .. }, Some(pic)) = (&self.phase, &self.tool_pic) {
            let (u, oy, fade) = if *t < 8 { (*unit, 16, 0) } else if *t < 23 { (*unit, 0, 0) } else { (*target, 0, ((*t - 23) * 16 / 24) as i32) };
            if *t < 47 {
                let (sx, sy) = (self.units[u].px as i32 - self.cam.0 + 8, self.units[u].py as i32 - self.cam.1 + oy);
                for yy in 0..pic.h as i32 {
                    for xx in 0..pic.w as i32 {
                        let c = pic.px[(yy as usize) * pic.w + xx as usize];
                        if c != 0 && ((xx * 7 + yy * 13) % 16) >= fade {
                            scr.fill(sx + xx, sy + yy, 1, 1, c);
                        }
                    }
                }
            }
        }
        if let Some((u, _, _, t)) = self.bean_anim.filter(|b| b.3 < 47) {
            if let Some(pic) = self.icons.item_big(&self.items, 87, &scr.pal) {
                let (oy, fade) = if t < 8 { (16, 0) } else if t < 23 { (0, 0) } else { (0, ((t - 23) * 16 / 24) as i32) };
                let (sx, sy) = (self.units[u].px as i32 - self.cam.0 + 8, self.units[u].py as i32 - self.cam.1 + oy);
                for yy in 0..pic.h as i32 {
                    for xx in 0..pic.w as i32 {
                        let c = pic.px[(yy as usize) * pic.w + xx as usize];
                        if c != 0 && ((xx * 7 + yy * 13) % 16) >= fade {
                            scr.fill(sx + xx, sy + yy, 1, 1, c);
                        }
                    }
                }
            }
        }
        let Some(f) = font else { return };
        // 데미지 숫자: 전각 숫자, 글자 0x12 테두리 0x18 (MP 는 0x45)
        for &(u, v, mp) in &self.dmg_nums {
            if let Some(un) = self.units.get(u) {
                let s: String = v.to_string().chars().map(|c| char::from_u32(0xFF10 + c.to_digit(10).unwrap_or(0)).unwrap_or(c)).collect();
                let (x, y) = (un.px as i32 - self.cam.0, un.py as i32 - self.cam.1);
                story::draw_text_outlined(scr, f, x, y, &s, if mp { 0x45 } else { 0x12 }, 0x18);
            }
        }
        if let Some((x, y, s, _)) = &self.popup {
            draw_text(scr, f, *x, *y, s, 251);
        }
        // 전투 시작 전 배치 칸 이름표·고정/원군 표식
        if !self.deploy_slots.is_empty() {
            let c_free = 254u8;
            let c_fix = 251u8;
            let c_sel = 250u8;
            for (idx, s) in self.deploy_slots.iter().enumerate() {
                let (sx, sy) = (s.x * CELL - self.cam.0, s.y * CELL - self.cam.1);
                if sx <= -CELL || sx >= 640 || sy < TOP_BAR - 8 || sy >= 480 {
                    continue;
                }
                if s.fixed {
                    story::draw_text_outlined(scr, f, sx + 8, sy + 1, "고정", c_fix, 0x18);
                } else if s.hidden {
                    story::draw_text_outlined(scr, f, sx + 8, sy + 1, "원군", c_free, 0x18);
                }
                if let Some(pid) = s.cur_person {
                    let nm = self.unit_display_name(pid);
                    let nw = story::text_width(&nm);
                    let fg = if self.deploy_sel == Some(idx) { c_sel } else if s.fixed { c_fix } else { 0x12 };
                    story::draw_text_outlined(scr, f, sx + (48 - nw) / 2, sy + 31, &nm, fg, 0x18);
                } else if !s.fixed {
                    let nw = story::text_width("빈칸");
                    story::draw_text_outlined(scr, f, sx + (48 - nw) / 2, sy + 16, "빈칸", c_free, 0x18);
                }
            }
        }
        // 위 정보 띠
        frame_box(scr, 0, 0, 640, 24);
        if !self.deploy_slots.is_empty() {
            let prompt = if let Some(sel_i) = self.deploy_sel {
                let who = self.deploy_slots.get(sel_i).and_then(|s| s.cur_person).map(|p| self.unit_display_name(p)).unwrap_or_default();
                format!("출진 배치: [{who}] 선택됨 — 바꿀 파란 자리를 누르세요")
            } else {
                let n_mov = self.deploy_slots.iter().filter(|s| !s.fixed).count();
                format!("출진 배치 (자유 {n_mov}칸) — 파란 칸 장수를 눌러 위치 변경")
            };
            draw_text(scr, f, 8, 4, &prompt, story::NAME);
        } else {
            let side_name = match &self.phase {
                Phase::Ai { side: Side::Enemy, .. } | Phase::TurnBanner { side: Side::Enemy, .. } => "적군",
                Phase::Ai { side: Side::Ally, .. } | Phase::TurnBanner { side: Side::Ally, .. } => "우군",
                _ => "아군",
            };
            draw_text(scr, f, 8, 4, &format!("{}턴/{}  {}", self.turn, self.turn_limit, side_name), story::TEXT);
        }
        // 날씨 (원작은 따로 216×50 날씨 창 — 맵을 가리지 않게 위 띠 안에 줄여서, 4장을 0.5초마다)
        if let Some((_, d)) = &self.weather_pic {
            let (wx, wy, ww, wh) = WEATHER_WIN;
            let k = ((self.anim_tick / 15) % 4) as usize;
            for y in 0..wh {
                for x in 0..ww {
                    let c = d.get(k * 10800 + (y * 50 / wh) as usize * 216 + (x * 216 / ww) as usize).copied().unwrap_or(0);
                    scr.fill(wx + x, wy + y, 1, 1, c);
                }
            }
            super::sortie::rect(scr, wx - 1, wy - 1, ww + 2, wh + 2, 0x18);
        }
        if self.deploy_slots.is_empty() && !self.objective.is_empty() {
            let ow = story::text_width(&self.objective);
            let ox = (WEATHER_WIN.0 - 8 - ow).min(200).max(144);
            draw_text(scr, f, ox, 4, &self.objective, story::NAME);
        }
        if matches!(self.phase, Phase::Deploy | Phase::PlayerIdle | Phase::Selected { .. } | Phase::Peek { .. } | Phase::Sys { .. }) {
            draw_text(scr, f, 568, 4, "[메뉴]", story::NAME);
        }
        // 선택된 부대 정보
        let sel = match &self.phase {
            Phase::Deploy => self.deploy_sel.and_then(|i| self.deploy_slots.get(i)).and_then(|s| s.cur_person).and_then(|p| self.unit_of(p)),
            Phase::Selected { unit, .. } | Phase::Peek { unit, .. } | Phase::Menu { unit, .. } | Phase::Targeting { unit, .. } | Phase::Moving { unit, .. } | Phase::StratList { unit, .. } | Phase::StratTarget { unit, .. } | Phase::ToolList { unit, .. } | Phase::ToolTarget { unit, .. } => Some(*unit),
            _ => None,
        };
        let mut shown_unit_box = None;
        if let Some(u) = sel.or(self.info_unit.filter(|_| matches!(self.phase, Phase::Deploy | Phase::PlayerIdle) && self.dmg_win.is_none()).map(|x| x.0)) {
            if let Some((ubx, uby)) = self.unit_box_pos(u) {
                self.draw_unit_box(scr, f, u, ubx, uby);
                shown_unit_box = Some((ubx, uby, 404, 96));
            }
        }
        if let Some((u, t)) = self.info_unit {
            self.info_unit = (t > 1 && sel.is_none()).then_some((u, t - 1));
        }
        if matches!(self.phase, Phase::Deploy) {
            let hi = crate::palette::nearest(&scr.pal, [208, 176, 112]);
            let acc = crate::palette::nearest(&scr.pal, [184, 136, 64]);
            frame_box(scr, 408, 384, 232, 96);
            for (bi, (bx, by, bw, bh, label, primary)) in [
                (0u8, (416, 392, 104, 36, "기본 배치", false)),
                (1u8, (528, 392, 104, 36, "랜덤 배치", false)),
                (2u8, (416, 436, 96, 36, "다음 자리", false)),
                (3u8, (520, 436, 112, 36, "전투 시작", true)),
            ] {
                frame_box(scr, bx, by, bw, bh);
                if self.deploy_hover_btn == Some(bi) {
                    scr.fill(bx + 3, by + 3, bw - 6, bh - 6, hi);
                } else if primary {
                    scr.fill(bx + 3, by + 3, bw - 6, bh - 6, acc);
                    super::sortie::rect(scr, bx + 2, by + 2, bw - 4, bh - 4, story::NAME);
                }
                let tw = story::text_width(label);
                let col = if primary && self.deploy_hover_btn != Some(bi) { 0x12 } else { story::TEXT };
                if primary && self.deploy_hover_btn != Some(bi) {
                    story::draw_text_outlined(scr, f, bx + (bw - tw) / 2, by + 10, label, 0x12, 0x18);
                } else {
                    draw_text(scr, f, bx + (bw - tw) / 2, by + 10, label, col);
                }
            }
        }
        if let Phase::Menu { unit, .. } = &self.phase {
            let (bx, by) = self.menu_pos(*unit);
            let items = self.menu_items(*unit);
            frame_box(scr, bx, by, 120, items.len() as i32 * 30 + 4);
            for (k, (name, ok)) in items.iter().enumerate() {
                // 명령 아이콘 (원작 CmdIcon.dll: 공격·책략·도구·대기)
                let ci = ["공격", "책략", "도구", "대기"].iter().position(|x| x == name);
                if let Some(p) = ci.and_then(|i| self.icons.pic(super::icons::COMMAND, i, &scr.pal)) {
                    scr.blit(&p, bx + 10, by + 8 + k as i32 * 30, Some(0));
                }
                draw_text(scr, f, bx + 32, by + 8 + k as i32 * 30, name, if *ok { story::TEXT } else { 24 });
            }
        }
        let draw_popup_scrollbar = |scr: &mut Screen, bx: i32, row_y0: i32, w: i32, n: usize, top: usize, hi: u8| {
            if n <= LIST_VIS {
                return;
            }
            let row_y1 = row_y0 + LIST_VIS as i32 * LIST_ROW_H;
            let sx = bx + w - 24;
            draw_text(scr, f, sx, row_y0 + 2, "▲", if top > 0 { story::NAME } else { 24 });
            draw_text(scr, f, sx, row_y1 - 18, "▼", if top + LIST_VIS < n { story::NAME } else { 24 });
            let th = (row_y1 - row_y0 - 40).max(18);
            scr.fill(sx + 4, row_y0 + 20, 8, th, 31);
            let max_top = n - LIST_VIS;
            let bar_h = ((th as usize * LIST_VIS) / n).max(18) as i32;
            let bar_y = row_y0 + 20 + (((th - bar_h) as usize * top) / max_top) as i32;
            scr.fill(sx + 4, bar_y, 8, bar_h, hi);
            super::sortie::rect(scr, sx + 4, bar_y, 8, bar_h, 0x18);
        };
        if let Phase::ToolList { list, .. } = &self.phase {
            let n = list.len();
            let (bx, by, w, h) = self.strat_box(n);
            let hi = crate::palette::nearest(&scr.pal, [208, 176, 112]);
            frame_box(scr, bx, by, w, h);
            draw_text(scr, f, bx + 12, by + 8, "도구 선택", story::NAME);
            if n > LIST_VIS {
                let info = format!("{}/{}", (self.list_sel + 1).min(n), n);
                let rw = story::text_width(&info);
                draw_text(scr, f, bx + w - 12 - rw, by + 8, &info, story::TEXT);
            }
            scr.fill(bx + 8, by + 27, w - 16, 1, 24);
            let row_y0 = by + 30;
            let rpad = if n > LIST_VIS { 30 } else { 12 };
            let top = self.list_top.min(n.saturating_sub(LIST_VIS));
            for (k, &inv) in list.iter().enumerate().skip(top).take(LIST_VIS) {
                let ry = row_y0 + (k - top) as i32 * LIST_ROW_H;
                if k == self.list_sel {
                    scr.fill(bx + 6, ry, w - 6 - rpad, LIST_ROW_H - 2, hi);
                }
                let it = self.inventory[inv].0;
                let cnt = self.inventory.iter().filter(|x| x.0 == it).count();
                if let Some(p) = self.icons.item(&self.items, it, &scr.pal) {
                    scr.blit(&p, bx + 10, ry + 3, Some(0));
                }
                draw_text(scr, f, bx + 30, ry + 4, &crate::officer::item_name(&self.items, it), story::TEXT);
                let cs = format!("×{cnt}");
                let cw = story::text_width(&cs);
                draw_text(scr, f, bx + w - rpad - 4 - cw, ry + 4, &cs, story::TEXT);
            }
            draw_popup_scrollbar(scr, bx, row_y0, w, n, top, hi);
        }
        if let Phase::StratList { unit, list, .. } = &self.phase {
            let n = list.len();
            let (bx, by, w, h) = self.strat_box(n);
            let hi = crate::palette::nearest(&scr.pal, [208, 176, 112]);
            frame_box(scr, bx, by, w, h);
            draw_text(scr, f, bx + 12, by + 8, "책략 선택", story::NAME);
            let mp = self.units[*unit].mp;
            let max_mp = self.units[*unit].off.mp_max(&self.items) as i32;
            let mps = format!("MP {mp}/{max_mp}");
            let mpw = story::text_width(&mps);
            draw_text(scr, f, bx + w - 12 - mpw, by + 8, &mps, story::TEXT);
            scr.fill(bx + 8, by + 27, w - 16, 1, 24);
            let row_y0 = by + 30;
            let rpad = if n > LIST_VIS { 30 } else { 12 };
            let top = self.list_top.min(n.saturating_sub(LIST_VIS));
            for (k, sid) in list.iter().enumerate().skip(top).take(LIST_VIS) {
                let ry = row_y0 + (k - top) as i32 * LIST_ROW_H;
                if k == self.list_sel {
                    scr.fill(bx + 6, ry, w - 6 - rpad, LIST_ROW_H - 2, hi);
                }
                if let Some(st) = self.strat(*sid) {
                    let need = self.strat_mp(*unit, *sid);
                    let col = if mp >= need && self.strat_block(*unit, *sid).is_none() { story::TEXT } else { 24 };
                    // 책략 아이콘 (원작 MgcIcon.dll, 계통 번호)
                    if let Some(p) = self.icons.pic(super::icons::MAGIC, st.cat as usize * 2, &scr.pal) {
                        scr.blit(&p, bx + 10, ry + 3, Some(0));
                    }
                    draw_text(scr, f, bx + 30, ry + 4, &st.name, col);
                    let ns = format!("MP {:>2}", need);
                    let nw = story::text_width(&ns);
                    draw_text(scr, f, bx + w - rpad - 4 - nw, ry + 4, &ns, col);
                }
            }
            draw_popup_scrollbar(scr, bx, row_y0, w, n, top, hi);
        }
        if let Some((m, _)) = &self.message {
            let mw = (story::text_width(m) + 32).max(220).min(620);
            let mx = 320 - mw / 2;
            let mut avoid: Vec<(i32, i32, i32, i32)> = Vec::with_capacity(4);
            if let Some(r) = shown_unit_box {
                avoid.push(r);
            }
            if !self.deploy_slots.is_empty() {
                avoid.push((0, 384, 640, 96));
            }
            match &self.phase {
                Phase::Menu { unit, .. } => {
                    let (bx, by) = self.menu_pos(*unit);
                    avoid.push((bx, by, 120, self.menu_items(*unit).len() as i32 * 30 + 4));
                }
                Phase::StratList { list, .. } => avoid.push(self.strat_box(list.len())),
                Phase::ToolList { list, .. } => avoid.push(self.strat_box(list.len())),
                Phase::Selected { .. } | Phase::Targeting { .. } | Phase::StratTarget { .. } | Phase::ToolTarget { .. } => {
                    if self.cursor.1 * CELL - self.cam.1 >= 380 || self.hover_cell.is_some_and(|(_, cy)| cy * CELL - self.cam.1 >= 380) {
                        avoid.push((0, 340, 640, 140));
                    }
                }
                _ => {}
            }
            let my = [440, 344, TOP_BAR + 10, 132, 280]
                .into_iter()
                .find(|&cy| !avoid.iter().any(|&(ax, ay, aw, ah)| mx < ax + aw + 4 && mx + mw > ax - 4 && cy < ay + ah + 4 && cy + 32 > ay - 4))
                .unwrap_or(132);
            frame_box(scr, mx, my, mw, 32);
            draw_text(scr, f, mx + 16, my + 8, m, story::TEXT);
        }
        match &self.phase {
            Phase::TurnBanner { side, t } if *side != Side::Ally && self.banner.is_some() && self.intro.is_none() => {
                // 원작 FUN_0044cc86: 맵을 바둑판으로 덮음 (아군 0x2d / 적군 0x3f), 가운데 큰 글자
                // 층 (2, 0x2a·0x3a) (1, 0x24·0x35) 위 0x12. 아군은 10단위 뒤 아래에 "제 n턴" (2, 0x1f) (1, 0x18)
                let enemy = *side == Side::Enemy;
                let tint = if enemy { 0x3f } else { 0x2d };
                for i in 0..640 * 480 {
                    scr.glaze.push((i as u32, scr.px[i], tint));
                }
                if let Some((m1, m2)) = &self.banner {
                    let draw = |scr: &mut Screen, m: &super::duel::Mask, y: i32, layers: [(i32, u8); 3]| {
                        scr.big_text(m, 320 - m.w / 2, y, &layers);
                    };
                    draw(scr, m1, 240 - m1.h / 2, if enemy { [(2, 0x3a), (1, 0x35), (0, 0x12)] } else { [(2, 0x2a), (1, 0x24), (0, 0x12)] });
                    if let (Some(m2), true) = (m2, *t >= 15) {
                        // 글자 칸 위를 16 + 2h 내린 가운데 → 가운데가 8 + h 아래
                        draw(scr, m2, 240 + 8 + m1.h - m2.h / 2, [(2, 0x1f), (1, 0x18), (0, 0x12)]);
                    }
                }
            }
            Phase::Over { won, .. } => {
                let s = if *won { "승리!" } else { "패배……" };
                frame_box(scr, 240, 200, 160, 60);
                draw_text(scr, f, 296, 222, s, story::NAME);
            }
            _ => {}
        }
        if let Some(f) = &self.fx {
            f.render(scr, self.cam);
        }
        // 책략 숫자 (원작 FUN_0042459c → FUN_00451ad1: 전각 외곽선 숫자, HP 0x12·MP 0x45·테두리 0x18, 연출이 끝날 때까지)
        for &(i, v, mp) in &self.cast_nums {
            let un = &self.units[i];
            let s: String = v.to_string().chars().map(|c| char::from_u32(0xFF10 + c.to_digit(10).unwrap_or(0)).unwrap_or(c)).collect();
            let (x, y) = (un.x * CELL - self.cam.0, un.y * CELL - self.cam.1);
            story::draw_text_outlined(scr, f, x, y, &s, if mp { 0x45 } else { 0x12 }, 0x18);
        }
        // 전체 지도 (원작 FUN_0044c8e8: 축소 그림 + 부대 4×4 점 — 조조군 0x2A, 우군 0xAD, 적 0xAC — + 보이는 범위)
        if let (Some(m), Some((x, y, w, h))) = (&self.minimap, self.minimap_rect()) {
            scr.fill(x - 2, y - 2, w + 4, h + 4, self.col[6]);
            scr.blit(m, x, y, None);
            for u in self.units.iter().filter(|u| u.visible && u.hp > 0) {
                let c = match u.side {
                    Side::Player => 0x2A,
                    Side::Ally => 0xAD,
                    Side::Enemy => 0xAC,
                };
                scr.fill(x + u.x * 6 + 1, y + u.y * 6 + 1, 4, 4, c);
            }
            if !self.deploy_slots.is_empty() {
                let c_free = 254u8;
                for (idx, s) in self.deploy_slots.iter().enumerate() {
                    if s.hidden && !s.fixed {
                        scr.fill(x + s.x * 6 + 1, y + s.y * 6 + 1, 4, 4, c_free);
                    }
                    if self.deploy_sel == Some(idx) && ((tick / 8) & 1) == 0 {
                        scr.fill(x + s.x * 6, y + s.y * 6, 6, 6, 0x12);
                    }
                }
            }
            let (vx, vy) = (x + self.cam.0 * 6 / CELL, y + self.cam.1 * 6 / CELL);
            let (vw, vh) = (640 * 6 / CELL, 480 * 6 / CELL);
            let c = self.col[4];
            scr.fill(vx, vy, vw.min(w), 1, c);
            scr.fill(vx, vy + vh.min(h) - 1, vw.min(w), 1, c);
            scr.fill(vx, vy, 1, vh.min(h), c);
            scr.fill(vx + vw.min(w) - 1, vy, 1, vh.min(h), c);
        }
        if self.intro.is_some() {
            // 원작 FUN_0044db19: 맵 전체에 어두운 바둑판 (FUN_00453cca 0x1f) + "작전개시" (원작 문자열 0x498a04, 층 2·1·위)
            // (바둑판은 폰 확대에서 뭉개지므로 이동 범위처럼 반반 섞음)
            for i in 0..640 * 480 {
                scr.glaze.push((i as u32, scr.px[i], 0x1f));
            }
            if let Some(m) = &self.intro_mask {
                scr.big_text(m, 320 - m.w / 2, 240 - m.h / 2, &[(2, 0x18), (1, 0x15), (0, 0x12)]);
            }
        }
        // 피해·회복 창
        // 레벨업 알림 창 (원작 FUN_00431a4d: 가운데, 폭 = 글자 수에 맞춘 32 단위, 높이 48, 글자 0xAC)
        if let Some(m) = self.lvup.as_ref().filter(|l| l.t >= 27).and_then(|l| l.msgs.front()) {
            let n = encoding_rs::EUC_KR.encode(m).0.len();
            let chars = n.div_ceil(2);
            let (units, pad) = if chars % 2 == 0 { ((chars / 2 + 1).max(2), 16) } else { ((chars / 2 + 2).max(2), 24) };
            let x = 320 - units as i32 * 16;
            let y = 240 - 48;
            story::frame_box(scr, x, y, units as i32 * 32, 48);
            draw_text(scr, f, x + pad, y + 16, m, 0xAC);
        }
        // 장비 레벨업: 알림 → 결과 창 (원작 FUN_004087df)
        if let Some(g) = self.gear_anim {
            if g.t >= g.msg_at() && g.t < g.win_at() {
                let m = if g.slot == 0 { "무기 레벨 업!" } else { "방어구 레벨 업!" };
                let x = 320 - 96;
                story::frame_box(scr, x, 240 - 48, 192, 48);
                draw_text(scr, f, x + 96 - story::text_width(m) / 2, 240 - 32, m, 0xAC);
            } else if g.t >= g.win_at() {
                let (wx, wy) = (320 - 0x80, 240 - 0x30);
                story::frame_box(scr, wx, wy, 256, 96);
                if let Some(ic) = self.icons.item_big(&self.items, g.id, &scr.pal) {
                    scr.blit(&ic, 320 - 0x70, 240 - 0x20, Some(0));
                }
                let col = |n: i32| wx + n * 8;
                let bytes = |s: &str| encoding_rs::EUC_KR.encode(s).0.len() as i32;
                let name = crate::officer::item_name(&self.items, g.id);
                draw_text(scr, f, col(9), 240 - 0x24, &name, story::TEXT);
                draw_text(scr, f, col(11 + bytes(&name)), 240 - 0x24, &format!("Lv {}", g.lv), story::TEXT);
                let who = self.unit_display_name(self.units[g.u].person);
                draw_text(scr, f, col(9), 240 - 0xC, &who, 0x3A);
                draw_text(scr, f, col(10 + bytes(&who)), 240 - 0xC, "장비중", story::TEXT);
                let label = if g.slot == 1 { "방어력" } else if crate::officer::item_stat(&self.items, g.id) == Some(2) { "정신력" } else { "공격력" };
                draw_text(scr, f, col(6), 240 + 0x14, label, story::TEXT);
                let p = |lv: u8| crate::officer::item_power(&self.items, g.id, lv);
                draw_text(scr, f, col(14), 240 + 0x14, &format!("+{} ->", p(g.lv.saturating_sub(1))), story::TEXT);
                draw_text(scr, f, col(22), 240 + 0x14, &format!("+{}", p(g.lv)), 0x2A);
            }
        }
        if let Some(w) = self.dmg_win.clone() {
            self.draw_dmg_win(scr, f, &w);
        }
        if let Some(d) = &self.duel {
            d.render(scr, f, &self.mark);
        }
        // 전투 메뉴
        if let Phase::Sys { list, .. } = &self.phase {
            let hi = crate::palette::nearest(&scr.pal, [208, 176, 112]);
            list.render(scr, f, hi);
        }
        self.ui.cam = self.cam;
        self.ui.render_overlay(scr, Some(f), tick);
    }

    /// 원작 게이지 (FUN_0045317f): 폭 128·높이 8, 바탕 31번, 채움은 MARK 8×8 무늬 (HP 0x80, MP 0x40, 경험치 0x140)
    fn gauge(&self, scr: &mut Screen, x: i32, y: i32, pat: usize, v: i32, max: i32) {
        scr.fill(x, y, 128, 8, 31);
        let w = if max > 0 { (v.max(0) * 100 / max * 128 / 100).min(128) } else { 0 };
        for yy in 0..8 {
            let c = self.mark.get(pat + yy as usize * 8).copied().unwrap_or(18);
            scr.fill(x, y + yy, w, 1, c);
        }
    }

    /// MARK 의 그림 한 장 (0 = 투명)
    fn mark_pic(&self, scr: &mut Screen, off: usize, w: i32, h: i32, x: i32, y: i32) {
        for yy in 0..h {
            for xx in 0..w {
                let c = self.mark.get(off + (yy * w + xx) as usize).copied().unwrap_or(0);
                if c != 0 {
                    scr.fill(x + xx, y + yy, 1, 1, c);
                }
            }
        }
    }

    /// 원작 전투 메뉴 (리소스 메뉴: 장수 일람·소유 아이템 일람·지형 정보 일람·승리 조건·미실행 부대 검색·턴 종료)
    fn sys_menu(&self) -> Phase {
        let mut l = super::ui::ListBox::new("메뉴", 240);
        l.y = 80;
        let started_turn = self.deploy_slots.is_empty();
        for (k, t) in ["장수 일람", "소유 아이템 일람", "지형 정보 일람", "승리 조건", "전투 보상", "미실행 부대 검색", "턴 종료"].into_iter().enumerate() {
            l.push(t, "", k < 5 || started_turn);
        }
        Phase::Sys { kind: 0, list: Box::new(l), units: Vec::new() }
    }

    fn sys_deploy_menu(&self) -> Phase {
        let mut l = super::ui::ListBox::new("출진 배치", 220);
        l.y = 120;
        for t in ["전투 시작", "랜덤 배치", "기본 배치", "다음 자리", "계속 배치"] {
            l.push(t, "", true);
        }
        Phase::Sys { kind: 9, list: Box::new(l), units: Vec::new() }
    }

    pub fn idle_phase(&self) -> Phase {
        if self.deploy_slots.is_empty() {
            Phase::PlayerIdle
        } else {
            Phase::Deploy
        }
    }

    fn deploy_btn_at(mx: i32, my: i32) -> Option<u8> {
        for (bi, (x, y, w, h)) in [
            (0u8, (416, 392, 104, 36)),
            (1u8, (528, 392, 104, 36)),
            (2u8, (416, 436, 96, 36)),
            (3u8, (520, 436, 112, 36)),
        ] {
            if mx >= x && mx < x + w && my >= y && my < y + h {
                return Some(bi);
            }
        }
        None
    }

    pub fn focus_deploy(&mut self, x: i32, y: i32) {
        let (mw, mh) = (self.cols * CELL, self.rows * CELL);
        self.cam.0 = (x * CELL + CELL / 2 - 320).clamp(0, (mw - 640).max(0));
        self.cam.1 = (y * CELL + CELL / 2 - 200).clamp(-TOP_BAR - 24, (mh - 376).max(-TOP_BAR));
    }

    fn deploy_unit_at(&self, c: (i32, i32)) -> Option<usize> {
        if self.deploy_slots.is_empty() {
            return None;
        }
        self.deploy_slots
            .iter()
            .find(|s| s.x == c.0 && s.y == c.1)
            .and_then(|s| s.cur_person)
            .and_then(|p| self.unit_of(p))
    }

    /// 전투 시작 전 배치 단계 준비: 바꿀 수 있는 비고정 장수·자리가 있으면 true 와 함께 Phase::Deploy 진입
    pub fn start_deploy(&mut self, forced_pids: &[usize], max_slots: usize) -> bool {
        if std::env::var("EKD5_NODEPLOY").is_ok() {
            return false;
        }
        let mut slots = Vec::new();
        for (k, &pid) in self.sortie.iter().enumerate() {
            let Some(u) = self.unit_of(pid) else { continue };
            let un = &self.units[u];
            let fixed = pid == 0 || forced_pids.contains(&pid) || self.s0_scripted_pids.contains(&pid);
            slots.push(DeploySlot {
                sortie_idx: k,
                x: un.x,
                y: un.y,
                dir: un.dir,
                hidden: !un.visible,
                fixed,
                default_person: Some(pid),
                cur_person: Some(pid),
            });
        }
        let cap = max_slots.min(15);
        if self.sortie.len() < cap {
            for k in self.sortie.len()..cap {
                if !self.slot_used.get(k).copied().unwrap_or(false) {
                    continue;
                }
                let (mut x, mut y) = self.slot_pos.get(k).copied().unwrap_or_else(|| self.slots.get(k).copied().unwrap_or((0, 0)));
                let hidden = self.slot_cur_hidden.get(k).copied().unwrap_or(false);
                let dir = self.slot_dir.get(k).copied().unwrap_or(0);
                if !hidden && (self.occupied(x, y) || slots.iter().any(|s| !s.hidden && s.x == x && s.y == y)) {
                    let mut found = None;
                    for d in [(0, -1), (1, 0), (0, 1), (-1, 0), (-1, -1), (1, -1), (1, 1), (-1, 1)] {
                        let (nx, ny) = (x + d.0, y + d.1);
                        if nx >= 0
                            && ny >= 0
                            && nx < self.cols
                            && ny < self.rows
                            && !self.occupied(nx, ny)
                            && !slots.iter().any(|s| !s.hidden && s.x == nx && s.y == ny)
                        {
                            found = Some((nx, ny));
                            break;
                        }
                    }
                    let Some(pos) = found else { continue };
                    (x, y) = pos;
                }
                while self.sortie.len() <= k {
                    self.sortie.push(usize::MAX);
                }
                slots.push(DeploySlot {
                    sortie_idx: k,
                    x,
                    y,
                    dir,
                    hidden,
                    fixed: false,
                    default_person: None,
                    cur_person: None,
                });
            }
        }
        let mov_officers = slots.iter().filter(|s| !s.fixed && s.default_person.is_some()).count();
        let mov_slots = slots.iter().filter(|s| !s.fixed).count();
        if mov_officers == 0 || mov_slots < 2 {
            return false;
        }
        self.deploy_slots = slots;
        self.deploy_sel = None;
        self.deploy_focus_idx = 0;
        self.deploy_hover_btn = None;
        if let Some(first) = self.deploy_slots.iter().find(|s| !s.fixed && s.cur_person.is_some()).or_else(|| self.deploy_slots.first()).cloned() {
            self.cursor = (first.x, first.y);
            self.focus_deploy(first.x, first.y);
            if let Some(u) = first.cur_person.and_then(|p| self.unit_of(p)) {
                self.info_unit = Some((u, 180));
            }
        }
        self.phase = Phase::Deploy;
        true
    }

    fn can_occupy_slot(&self, pid: Option<usize>, slot: &DeploySlot) -> bool {
        let Some(pid) = pid else { return true };
        let Some(u) = self.unit_of(pid) else { return false };
        slot.hidden || self.move_cost_of(u, slot.x, slot.y).is_some()
    }

    pub fn apply_deploy_slots(&mut self) {
        let snap = self.deploy_slots.clone();
        for s in &snap {
            while self.sortie.len() <= s.sortie_idx {
                self.sortie.push(usize::MAX);
            }
            self.sortie[s.sortie_idx] = s.cur_person.unwrap_or(usize::MAX);
            if let Some(u) = s.cur_person.and_then(|p| self.unit_of(p)) {
                let un = &mut self.units[u];
                un.x = s.x;
                un.y = s.y;
                un.px = (s.x * CELL) as f32;
                un.py = (s.y * CELL) as f32;
                un.dir = s.dir;
                un.visible = !s.hidden;
                un.fade = 16;
                un.path.clear();
            }
        }
        self.ai_dirty = true;
    }

    pub fn try_swap_deploy(&mut self, a: usize, b: usize) -> bool {
        if a == b || a >= self.deploy_slots.len() || b >= self.deploy_slots.len() {
            self.deploy_sel = None;
            return false;
        }
        if self.deploy_slots[a].fixed || self.deploy_slots[b].fixed {
            self.sounds.push("SE01.WAV".into());
            self.message = Some(("고정 배치 장수는 옮길 수 없습니다".into(), 45));
            return false;
        }
        let pa = self.deploy_slots[a].cur_person;
        let pb = self.deploy_slots[b].cur_person;
        if !self.can_occupy_slot(pa, &self.deploy_slots[b]) || !self.can_occupy_slot(pb, &self.deploy_slots[a]) {
            self.sounds.push("SE01.WAV".into());
            self.message = Some(("해당 병종이 설 수 없는 지형입니다".into(), 50));
            return false;
        }
        self.deploy_slots[a].cur_person = pb;
        self.deploy_slots[b].cur_person = pa;
        self.deploy_sel = None;
        self.apply_deploy_slots();
        let (bx, by) = (self.deploy_slots[b].x, self.deploy_slots[b].y);
        self.cursor = (bx, by);
        if let Some(u) = self.deploy_slots[b].cur_person.and_then(|p| self.unit_of(p)) {
            self.info_unit = Some((u, 180));
        }
        self.sounds.push("SE02.WAV".into());
        true
    }

    pub fn reset_deploy_default(&mut self) {
        for s in &mut self.deploy_slots {
            s.cur_person = s.default_person;
        }
        self.deploy_sel = None;
        self.apply_deploy_slots();
        self.sounds.push("SE02.WAV".into());
        self.message = Some(("원래 출진 순서대로 배치했습니다".into(), 45));
    }

    pub fn randomize_deploy(&mut self) {
        let mov: Vec<usize> = (0..self.deploy_slots.len()).filter(|&i| !self.deploy_slots[i].fixed).collect();
        if mov.len() < 2 {
            return;
        }
        self.rng = self.rng.wrapping_add(self.anim_tick.wrapping_mul(0x9E37_79B9) | 1);
        let prev: Vec<Option<usize>> = mov.iter().map(|&i| self.deploy_slots[i].cur_person).collect();
        let mut chosen = prev.clone();
        let can_differ = {
            let mut distinct = prev.clone();
            distinct.dedup();
            distinct.len() >= 2
        };
        for attempt in 0..48 {
            let mut cand = prev.clone();
            for i in (1..cand.len()).rev() {
                let j = self.rand((i + 1) as i32) as usize;
                cand.swap(i, j);
            }
            let valid = mov.iter().zip(&cand).all(|(&si, &pid)| self.can_occupy_slot(pid, &self.deploy_slots[si]));
            if valid {
                chosen = cand;
                if !can_differ || chosen != prev || attempt >= 40 {
                    break;
                }
            }
        }
        for (&si, pid) in mov.iter().zip(chosen) {
            self.deploy_slots[si].cur_person = pid;
        }
        self.deploy_sel = None;
        self.apply_deploy_slots();
        self.sounds.push("SE02.WAV".into());
        self.message = Some(("고정 장수를 제외하고 무작위로 배치했습니다".into(), 45));
    }

    pub fn cycle_deploy_focus(&mut self) {
        let mov: Vec<usize> = (0..self.deploy_slots.len()).filter(|&i| !self.deploy_slots[i].fixed).collect();
        if mov.is_empty() {
            return;
        }
        self.deploy_focus_idx = (self.deploy_focus_idx + 1) % mov.len();
        let si = mov[self.deploy_focus_idx];
        let (x, y, pid) = (self.deploy_slots[si].x, self.deploy_slots[si].y, self.deploy_slots[si].cur_person);
        self.cursor = (x, y);
        self.focus_deploy(x, y);
        if let Some(u) = pid.and_then(|p| self.unit_of(p)) {
            self.info_unit = Some((u, 180));
        }
        self.sounds.push("SE02.WAV".into());
    }

    pub fn finish_deploy(&mut self) {
        self.apply_deploy_slots();
        self.deploy_slots.clear();
        self.deploy_sel = None;
        self.deploy_hover_btn = None;
        if let Some(u) = self.unit_of(0).filter(|&u| self.units[u].visible && self.units[u].hp > 0).or_else(|| self.alive(Side::Player).next()) {
            let (x, y) = (self.units[u].x, self.units[u].y);
            self.cursor = (x, y);
            self.focus(x, y);
        }
        if self.pending_intro && self.intro_mask.is_some() {
            self.pending_intro = false;
            self.intro = Some(0);
        }
        self.sounds.push("SE02.WAV".into());
        self.phase = Phase::TurnBanner { t: 0, side: Side::Player };
    }

    fn sys_units(&self) -> Phase {
        let mut l = super::ui::ListBox::new("장수 일람", 520);
        l.y = 20;
        l.visible = 15;
        let mut units = Vec::new();
        for side in [Side::Player, Side::Ally, Side::Enemy] {
            for i in self.alive(side) {
                let u = &self.units[i];
                let name = self.unit_display_name(u.person);
                let job = self.job_names.get(u.job as usize).cloned().unwrap_or_default();
                let tag = match side {
                    Side::Player => if u.acted { "아군 ·" } else { "아군" },
                    Side::Ally => "우군",
                    Side::Enemy => "적군",
                };
                l.push(format!("{tag} {name}"), format!("{job} Lv{:2} HP{:3}/{:3} MP{:3}", u.level, u.hp, u.max_hp, u.mp), true);
                units.push(i);
            }
        }
        l.footer = "고르면 그 장수로 이동".into();
        Phase::Sys { kind: 1, list: Box::new(l), units }
    }

    fn sys_items(&self) -> Phase {
        let mut l = super::ui::ListBox::new("소유 아이템 일람", 420);
        l.y = 30;
        let mut ids = Vec::new();
        for &(it, lv) in &self.inventory {
            let s = crate::officer::item_stat(&self.items, it).map_or(String::new(), |_| format!("Lv{lv}"));
            l.push(crate::officer::item_name(&self.items, it), s, false);
            ids.push(it);
        }
        if ids.is_empty() {
            l.push("(없음)", "", false);
        }
        l.icons = ids.iter().map(|&i| self.icons.item(&self.items, i, &self.pal_cache)).collect();
        Phase::Sys { kind: 2, list: Box::new(l), units: Vec::new() }
    }

    fn sys_terrain(&self) -> Phase {
        // 이 맵에 있는 지형마다: 조조군 장수들(직업이 다른) 기준 지형 효과·이동 비용
        let mut l = super::ui::ListBox::new("지형 정보 일람", 560);
        l.y = 20;
        l.visible = 14;
        let mut seen: Vec<u8> = self.terrain.clone();
        seen.sort();
        seen.dedup();
        let mut jobs: Vec<(String, u8)> = Vec::new();
        for i in self.alive(Side::Player) {
            let j = self.units[i].job;
            if !jobs.iter().any(|x| x.1 / 3 == j / 3) && jobs.len() < 3 {
                jobs.push((self.job_names.get(j as usize).cloned().unwrap_or_default(), j));
            }
        }
        let head: Vec<String> = jobs.iter().map(|j| j.0.clone()).collect();
        l.title = format!("지형 정보 일람   {}", head.join(" / "));
        for t in seen {
            let name = self.terrain_names.get(t as usize).cloned().unwrap_or_else(|| format!("지형{t}"));
            let cols: Vec<String> = jobs
                .iter()
                .map(|(_, j)| {
                    let row = Self::move_row(*j);
                    let eff = self.terrain_tab.get(row * 60 + (t as usize).min(29)).map_or(0, |&v| v as i32 * 10);
                    match self.terrain_tab.get(row * 60 + 30 + (t as usize).min(29)) {
                        Some(&0xFF) | None => format!("{eff:3}% ×"),
                        Some(&c) => format!("{eff:3}% {c}"),
                    }
                })
                .collect();
            l.push(name, cols.join("  "), false);
        }
        l.footer = "효과 % · 이동 비용 (× 못 감)".into();
        Phase::Sys { kind: 3, list: Box::new(l), units: Vec::new() }
    }

    fn sys_victory(&self) -> Phase {
        let mut l = super::ui::ListBox::new("승리 조건", 460);
        l.y = 60;
        let t = if self.victory_text.is_empty() { self.objective.clone() } else { self.victory_text.clone() };
        for line in t.split('\n') {
            l.push(line.to_string(), "", false);
        }
        Phase::Sys { kind: 4, list: Box::new(l), units: Vec::new() }
    }

    /// 원작 FUN_00407b47: 부대 표시에 쓸 이름 (뒤에 붙은 번호 0..9 제거, 예: "황건적01" → "황건적")
    fn unit_display_name(&self, person: usize) -> String {
        self.names.get(person).map_or("", |s| s.as_str()).chars().filter(|c| !c.is_ascii_digit()).collect()
    }

    /// 피해·회복 창 (원작 FUN_00452964: 우군·적 4×2칸 — 이름 테두리 색 0xAD/0xAC, HP·MP /
    /// FUN_00452016: 조조군 4×3칸 — 이름 테두리 0x2A, HP·MP·경험치 + 무기·방어구 경험치). 부대 오른쪽 옆
    fn draw_dmg_win(&self, scr: &mut Screen, f: &Font, w: &DmgWin) {
        let un = &self.units[w.u];
        let player = un.side == Side::Player;
        let (ww, wh) = (192, if player { 144 } else { 96 });
        let (ux, uy) = (un.x * CELL - self.cam.0, un.y * CELL - self.cam.1);
        let wx = if ux + CELL + 8 + ww <= 640 { ux + CELL + 8 } else { (ux - ww - 8).max(0) };
        let wy = uy.clamp(60, 480 - wh);
        frame_box(scr, wx, wy, ww, wh);
        let nc = match un.side {
            Side::Player => 0x2A,
            Side::Ally => 0xAD,
            Side::Enemy => 0xAC,
        };
        let name = self.unit_display_name(un.person);
        story::draw_text_outlined(scr, f, wx + 8, wy + 8, &name, 0x12, nc);
        // 원작 MoveToXY(local_18 + 9) = wx + 80, MoveToXY(local_18 + 14) = wx + 120 (Lv 두 자리와 병과 이름이 절대 안 겹침)
        draw_text(scr, f, wx + 80, wy + 8, &format!("Lv{:2}", un.level), story::TEXT);
        let job = self.job_names.get(un.job as usize).cloned().unwrap_or_default();
        draw_text(scr, f, wx + 120, wy + 8, &job, story::TEXT);
        let hp = w.at(w.hp);
        self.mark_pic(scr, 0x180, 24, 24, wx + 8, wy + 32);
        draw_text(scr, f, wx + 64, wy + 30, &format!("{hp:3}/{:3}", un.max_hp), story::TEXT);
        self.gauge(scr, wx + 40, wy + 48, 0x80, hp, un.max_hp);
        let mp = w.at(w.mp);
        self.mark_pic(scr, 0x3C0, 24, 24, wx + 8, wy + 56);
        let mp_max = un.off.mp_max(&self.items) as i32;
        draw_text(scr, f, wx + 64, wy + 54, &format!("{mp:3}/{mp_max:3}"), story::TEXT);
        self.gauge(scr, wx + 40, wy + 72, 0x40, mp, mp_max);
        if player {
            let ex_max = un.level >= 50 || un.off.exp == 0xFF;
            let ex = if ex_max { 100 } else { w.at(w.ex) };
            self.mark_pic(scr, 0x600, 24, 24, wx + 8, wy + 80);
            let ex_txt = if ex_max { "    MAX".to_string() } else { format!("{ex:3}/100") };
            draw_text(scr, f, wx + 64, wy + 78, &ex_txt, story::TEXT);
            self.gauge(scr, wx + 40, wy + 96, 0x140, ex, 100);
            // 무기·방어구 경험치 (원작 아이콘 0x1A6C0 / 0x1A7C0, 16×16)
            if let Some((wid, lv)) = un.off.weapon {
                self.mark_pic(scr, 0x1A6C0, 16, 16, wx + 16, wy + 112);
                let full = lv >= Officer::gear_max(&self.items, wid) || un.off.gear_exp[0] == 0xFF;
                let gt = if full { format!("Lv{lv} MAX") } else { format!("Lv{lv} {:2}", w.at(w.wex)) };
                draw_text(scr, f, wx + 36, wy + 112, &gt, story::TEXT);
            }
            if let Some((aid, lv)) = un.off.armor {
                self.mark_pic(scr, 0x1A7C0, 16, 16, wx + 104, wy + 112);
                let full = lv >= Officer::gear_max(&self.items, aid) || un.off.gear_exp[1] == 0xFF;
                let gt = if full { format!("Lv{lv} MAX") } else { format!("Lv{lv} {:2}", w.at(w.aex)) };
                draw_text(scr, f, wx + 124, wy + 112, &gt, story::TEXT);
            }
        }
        if let Some(note) = &w.note {
            let tw = story::text_width(note);
            let nx = (ux + 24 - tw / 2).clamp(4, 636 - tw);
            let ny = (uy - 18).max(26);
            story::draw_text_outlined(scr, f, nx, ny, note, 251, 0x18);
        }
    }

    /// 부대 정보창 (원작 FUN_0044261e / FUN_0044250b: 진영 색 테두리 이름 + 병과 + Lv, 하트·깃털 게이지, 지형 그림)
    fn draw_unit_box(&self, scr: &mut Screen, f: &Font, u: usize, bx: i32, by: i32) {
        let un = &self.units[u];
        frame_box(scr, bx, by, 404, 96);
        let nc = match un.side {
            Side::Player => 0x2A,
            Side::Ally => 0xAD,
            Side::Enemy => 0xAC,
        };
        let name = self.unit_display_name(un.person);
        let job = self.job_names.get(un.job as usize).cloned().unwrap_or_default();
        story::draw_text_outlined(scr, f, bx + 12, by + 8, &name, 0x12, nc);
        draw_text(scr, f, bx + 92, by + 8, &job, story::TEXT);
        draw_text(scr, f, bx + 168, by + 8, &format!("Lv{:2}", un.level), story::TEXT);
        self.mark_pic(scr, 0x180, 24, 24, bx + 8, by + 28);
        self.gauge(scr, bx + 40, by + 36, 0x80, un.hp, un.max_hp);
        draw_text(scr, f, bx + 176, by + 32, &format!("{:3}/{:3}", un.hp.max(0), un.max_hp), story::TEXT);
        self.mark_pic(scr, 0x3C0, 24, 24, bx + 8, by + 54);
        let mp_max = un.off.mp_max(&self.items) as i32;
        self.gauge(scr, bx + 40, by + 62, 0x40, un.mp, mp_max);
        draw_text(scr, f, bx + 176, by + 58, &format!("{:3}/{mp_max:3}", un.mp.max(0)), story::TEXT);
        // 경험치
        let ex_max = un.level >= 50 || un.off.exp == 0xFF;
        let ex_val = if un.side != Side::Player { 0 } else if ex_max { 100 } else { un.off.exp as i32 };
        self.gauge(scr, bx + 40, by + 84, 0x140, ex_val, 100);
        draw_text(scr, f, bx + 12, by + 78, "EXP", story::TEXT);
        let ex_txt = if un.side != Side::Player { "   ---".to_string() } else if ex_max { "   MAX".to_string() } else { format!("{ex_val:3}/100") };
        draw_text(scr, f, bx + 176, by + 78, &ex_txt, story::TEXT);
        // 지형 그림·효과
        let t = self.terr(un.x, un.y);
        if let Some(p) = self.icons.pic(super::icons::TERRAIN, t as usize, &scr.pal) {
            scr.blit(&p, bx + 290, by + 10, None);
        }
        let eff = self.terrain_bonus(un.job, un.x, un.y);
        draw_text(scr, f, bx + 280, by + 66, &format!("{eff:>3}%"), story::TEXT);
    }

}

/// 떠나는 연출 길이 (원작 단위 1/20 초, FUN_00443b0b)
fn leave_units(kind: u8) -> u32 {
    match kind {
        0 => 12,
        1 => 16,
        _ => 68,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_battle() -> Option<Battle> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/DATA.E5");
        let raw = std::fs::read(path).ok()?;
        let items = Rc::new(crate::ls12::get(&raw, 1)?);
        let jobs = Rc::new(crate::ls12::get(&raw, 3)?);
        let terrain_tab = Rc::new(crate::ls12::get(&raw, 4)?);
        let strategies = Rc::new(strategy::parse(&crate::ls12::get(&raw, 5)?));
        let mut b = Battle::new(0, jobs, terrain_tab);
        b.items = items;
        b.strategies = strategies;
        b.cols = 12;
        b.rows = 12;
        b.terrain = vec![0; 144];
        b.overlay = vec![0xFF; 144];
        Some(b)
    }

    fn spawn(b: &mut Battle, person: usize, side: Side, job: u8, lv: u8, x: i32, y: i32) -> usize {
        let mut off = Officer {
            person,
            job,
            level: lv,
            exp: 0,
            stats: [80, 80, 80, 80, 80],
            base: [80, 80, 80, 80, 80],
            max_hp: 200,
            max_mp: 100,
            weapon: None,
            armor: None,
            acc: None,
            gear_exp: [0; 2],
        };
        let hp = off.hp_max(&b.items) as i32;
        let mp = off.mp_max(&b.items) as i32;
        off.exp = 10;
        let idx = b.units.len();
        b.units.push(Unit {
            person,
            side,
            x,
            y,
            px: (x * CELL) as f32,
            py: (y * CELL) as f32,
            path: VecDeque::new(),
            dir: 0,
            hp,
            max_hp: hp,
            level: lv as i32,
            job,
            off,
            mp,
            state: [3; 5],
            mv_state: 3,
            status: 0,
            acted: false,
            visible: true,
            gone: false,
            ai: if side == Side::Player { 7 } else { 1 },
            ai_person: None,
            ai_target: None,
            sprite: None,
            atk: None,
            spc: None,
            sprite_idx: 0,
            pose: None,
            fade: 0,
            leave: None,
            motion: None,
            appear: None,
            third: false,
            end_dir: None,
        });
        idx
    }

    #[test]
    fn meteor_mace_confuse_prevents_counterattack_and_zero_dmg_no_status() {
        let Some(mut b) = test_battle() else { return };
        // 초선(무희 job=36) + 유성추(item=30, 혼란 '#') vs 인접 보병(job=3)
        let diaochan = spawn(&mut b, 18, Side::Player, 36, 20, 5, 5);
        b.units[diaochan].off.weapon = Some((30, 3));
        b.units[diaochan].off.stats[3] = 200; // 명중 보장
        let foe = spawn(&mut b, 50, Side::Enemy, 3, 20, 5, 6);
        b.units[foe].off.stats[3] = 50;

        for seed in 1..30 {
            b.rng = seed * 9973;
            b.units[diaochan].hp = 200;
            b.units[foe].hp = 200;
            b.units[foe].status = 0;
            b.resolve(diaochan, foe);
            assert!(!b.strikes.is_empty());
            assert_eq!(b.strikes[0].targets[0].set_status, status::CONFUSE);
            // 유성추로 첫 타에 혼란이 걸렸으므로 적의 반격 타격이 절대 없어야 함
            assert!(
                b.strikes.iter().all(|s| s.attacker == diaochan),
                "confused enemy must never counterattack (seed={seed}, strikes={:?})",
                b.strikes
            );
        }

        // 실제 attack_step + animate 끝까지 진행했을 때 혼란 상태 반영 및 반격 0회 확인
        b.units[diaochan].hp = 200;
        b.units[foe].hp = 200;
        b.units[foe].status = 0;
        b.cast_log.clear();
        let mut ticks = 0;
        while !b.attack_step(diaochan, foe, ticks) {
            b.animate();
            ticks += 1;
            assert!(ticks < 300);
        }
        assert_ne!(b.units[foe].status & status::CONFUSE, 0);
        assert_eq!(b.units[diaochan].hp, 200, "초선이 반격 피해를 입으면 안 됨");

        // 황금갑옷(45) + 옥새(82, 100% 회심) 조합으로 피해가 0 으로 막혔을 때는 상태이상이 걸리지 않고 반격 가능해야 함 (FUN_00405be9)
        b.units[diaochan].off.acc = Some(82);
        b.units[foe].off.armor = Some((45, 3));
        b.units[foe].hp = 200;
        b.units[foe].status = 0;
        b.units[diaochan].off.stats[3] = 60; // 연속공격 안 뜨게
        b.units[foe].off.stats[3] = 60;
        b.rng = 42;
        b.resolve(diaochan, foe);
        assert_eq!(b.strikes[0].targets[0].dmg, Some(0));
        assert_eq!(b.strikes[0].targets[0].set_status, 0);
        assert!(b.strikes.iter().any(|s| s.attacker == foe), "0-damage blocked hit should not confuse, so foe counters");
    }

    #[test]
    fn snake_spear_and_catapult_swing_once_per_volley() {
        let Some(mut b) = test_battle() else { return };
        // 장비(기병 job=9) + 사모(item=26, '+' splash=4) → 주 대상(6,5) + 뒤 칸(7,5) 동시 타격
        let zhang = spawn(&mut b, 4, Side::Player, 9, 20, 5, 5);
        b.units[zhang].off.weapon = Some((26, 1));
        b.units[zhang].off.stats = [120, 100, 60, 80, 80];
        let e1 = spawn(&mut b, 51, Side::Enemy, 6, 20, 6, 5);
        let e2 = spawn(&mut b, 52, Side::Enemy, 6, 20, 7, 5);

        b.rng = 7;
        b.cast_log.clear();
        let mut ticks = 0;
        while !b.attack_step(zhang, e1, ticks) {
            b.animate();
            ticks += 1;
            assert!(ticks < 400);
        }
        let atk_logs: Vec<&String> = b.cast_log.iter().filter(|s| s.starts_with("@공격")).collect();
        assert_eq!(atk_logs.len(), 1, "사모 1회 공격 시 공격 동작은 1번만 나와야 함: {atk_logs:?}");
        assert_eq!(atk_logs[0], "@공격 4→51,52");
        assert!(b.units[e1].hp < 200 && b.units[e2].hp < 200, "두 적 모두 피해를 입어야 함");
        assert_eq!(b.units[zhang].off.gear_exp[0], 3, "무기 경험치는 대상 수만큼 중복 가산되지 않고 최대치 1회만 증가");

        // 중포차(job=0x10, splash=1 십자 5칸): 1번 발사로 중심+상하좌우 5부대 타격 (과거 5번 휘두르던 문제 수정 확인)
        let cat = spawn(&mut b, 10, Side::Player, 0x10, 20, 1, 9);
        b.units[cat].off.weapon = Some((12, 1));
        b.units[cat].off.acc = Some(71); // 가죽장갑으로 명중 100%, 순발력은 동등하게 두어 단타 검증
        let c0 = spawn(&mut b, 60, Side::Enemy, 3, 20, 5, 9);
        let c1 = spawn(&mut b, 61, Side::Enemy, 3, 20, 5, 8);
        let c2 = spawn(&mut b, 62, Side::Enemy, 3, 20, 6, 9);
        let c3 = spawn(&mut b, 63, Side::Enemy, 3, 20, 5, 10);
        let c4 = spawn(&mut b, 64, Side::Enemy, 3, 20, 4, 9);
        b.rng = 99;
        b.cast_log.clear();
        let mut ticks = 0;
        while !b.attack_step(cat, c0, ticks) {
            b.animate();
            ticks += 1;
            assert!(ticks < 600);
        }
        let atk_logs: Vec<&String> = b.cast_log.iter().filter(|s| s.starts_with("@공격")).collect();
        assert_eq!(atk_logs.len(), 1, "중포차 1회 포격 시 공격 동작은 1번만 나와야 함: {atk_logs:?}");
        for &u in &[c0, c1, c2, c3, c4] {
            assert!(b.units[u].hp < 200, "십자 범위 적 {u} 피해 누락");
        }
        assert_eq!(b.units[cat].off.gear_exp[0], 3, "중포차 무기 경험치도 타격당 1회만 증가");
    }

    #[test]
    fn temptation_absorbs_hp_and_dancer_doubles_damage_and_espionage_absorbs_mp() {
        let Some(mut b) = test_battle() else { return };
        let diaochan = spawn(&mut b, 18, Side::Player, 36, 20, 5, 5);
        let mage = spawn(&mut b, 7, Side::Player, 24, 20, 4, 5);
        let foe = spawn(&mut b, 70, Side::Enemy, 3, 20, 5, 6);
        b.units[diaochan].off.stats[2] = 92;
        b.units[mage].off.stats[2] = 92;
        b.units[foe].off.stats[2] = 60;

        let base_mage = b.strat_damage_base(mage, foe, 20, strategy::power(20), 7);
        let base_dancer = b.strat_damage_base(diaochan, foe, 20, strategy::power(20), 7);
        assert_eq!(base_dancer, base_mage * 2, "원작 FUN_0043e0ba: 무희계(병종 12)는 유혹 피해가 정확히 2배");
        assert!(
            b.strat_rate_for(diaochan, foe, 20) > b.strat_rate_for(mage, foe, 20),
            "원작 FUN_0043d84f: 무희계는 유혹 명중률 1.5배"
        );

        b.units[diaochan].hp = 80;
        b.units[diaochan].mp = 50;
        b.units[foe].hp = 200;
        b.dmg_queue.clear();
        b.rng = 123;
        b.cast_apply(diaochan, 20, (5, 6));
        let dealt = 200 - b.units[foe].hp;
        assert!(dealt > 50, "무희 유혹 피해량 확인: {dealt}");
        assert_eq!(b.units[diaochan].hp, (80 + dealt).min(200), "유혹으로 깎은 만큼 내 HP가 차야 함");
        assert_eq!(b.units[diaochan].mp, 42, "유혹 MP 8 소모");
        assert_eq!(b.dmg_queue.len(), 2, "적 피해 창 뒤에 초선 회복+경험치 창 1개가 이어져야 함");
        assert_eq!(b.dmg_queue[0].u, foe);
        assert_eq!(b.dmg_queue[1].u, diaochan);
        assert_eq!(b.dmg_queue[1].hp, (80, (80 + dealt).min(200)));

        let ai_dancer = spawn(&mut b, 71, Side::Enemy, 36, 20, 8, 8);
        let _p_target = spawn(&mut b, 0, Side::Player, 0, 20, 8, 9);
        assert_eq!(b.ai_strat_score(ai_dancer, 20, (8, 8), (8, 9)), 0);
        b.units[ai_dancer].hp = 100;
        b.rng = 1;
        assert!(b.ai_strat_score(ai_dancer, 20, (8, 8), (8, 9)) > 0);

        // 첩보(sid=22, 0x16): 상대 MP 를 빼앗아 시전자 MP 에 보탬 (FUN_004255a5)
        b.units[mage].mp = 20;
        b.units[foe].mp = 60;
        b.dmg_queue.clear();
        b.rng = 5;
        b.cast_apply(mage, 22, (5, 6));
        let drained = 60 - b.units[foe].mp;
        assert!(drained > 0);
        assert_eq!(b.units[mage].mp, 16 + drained);
        assert_eq!(b.dmg_queue.len(), 2);
        assert_eq!(b.dmg_queue[1].u, mage);
        assert_eq!(b.dmg_queue[1].mp, (16, 16 + drained));
    }

    #[test]
    fn strategy_ranges_areas_and_primary_target_rules() {
        let Some(mut b) = test_battle() else { return };
        let r4 = Battle::range_offsets(4);
        assert_eq!(r4.len(), 36);
        for p in [(-4, 0), (4, 0), (0, -4), (0, 4)] {
            assert!(r4.contains(&p), "kind=4 must contain {p:?}");
        }
        assert_eq!((b.strat(49).unwrap().range, b.strat(49).unwrap().area), (13, 1));
        assert_eq!((b.strat(51).unwrap().range, b.strat(51).unwrap().area), (13, 1));
        assert_eq!((b.strat(50).unwrap().range, b.strat(50).unwrap().area), (12, 2));
        assert_eq!((b.strat(52).unwrap().range, b.strat(52).unwrap().area), (12, 2));
        assert_eq!(Battle::area_cells(6, (5, 5), (0, 1)).len(), 25);

        let caster = spawn(&mut b, 0, Side::Player, 0, 30, 5, 5);
        let ally1 = spawn(&mut b, 1, Side::Player, 3, 20, 5, 7);
        let ally2 = spawn(&mut b, 2, Side::Player, 3, 20, 5, 8);
        assert!(!b.strat_can_aim(caster, 51, (5, 6)), "빈 칸에는 고양 시전 불가");
        assert!(b.strat_can_aim(caster, 51, (5, 7)), "아군 부대 칸에는 고양 시전 가능");
        assert_eq!(b.strat_victims(caster, 51, (5, 7)), vec![ally1, ally2]);

        let adj_ally = spawn(&mut b, 3, Side::Player, 3, 20, 6, 5);
        b.units[adj_ally].acted = true;
        assert!(!b.strat_cells(caster, 57).contains(&(5, 5)));
        assert!(!b.strat_can_aim(caster, 57, (5, 5)));
        assert!(b.strat_can_aim(caster, 57, (6, 5)));
    }

    #[test]
    fn fruits_and_exp_fruit_match_original_mechanics() {
        let Some(mut b) = test_battle() else { return };
        let u = spawn(&mut b, 0, Side::Player, 0, 20, 5, 5);
        b.units[u].off.base = [44, 40, 40, 40, 40]; // 무력 88 (등급 3), 열매 1개 먹으면 45(90, 최고 등급 4!)
        b.units[u].off.stats[0] = 100;
        b.units[u].state[0] = 3;

        // 무력의 열매 (item=98, kind=0x46, v=2)
        b.inventory.push((98, 1));
        let msg = b.use_tool(0, u);
        assert_eq!(msg, "무력+2");
        assert_eq!(b.units[u].off.base[0], 45, "내부 기본치 +1 (= 표시 무력 +2, 성장 등급 상승)");
        assert_eq!(b.units[u].off.stats[0], 101, "실제 공격력 +1");
        assert_eq!(b.units[u].state[0], 6, "일시 공격력 상승 버프 부여");
        assert_eq!(b.fx_req.as_ref().map(|x| x.0), Some(34), "공격력 상승 MEFF 34 요청");

        // 경험의 열매 (item=103, kind=0x4B, v=100): 레벨업 + HP·MP 전회복 + Lv50 사용 불가
        b.units[u].hp = 10;
        b.units[u].mp = 3;
        b.inventory.push((103, 1));
        assert!(b.tool_refusal(0, u).is_none());
        b.use_tool(0, u);
        assert_eq!(b.units[u].off.level, 21);
        assert_eq!(b.units[u].hp, b.units[u].max_hp, "경험의 열매 사용 시 HP 전회복");
        assert_eq!(b.units[u].mp, b.units[u].off.mp_max(&b.items) as i32, "경험의 열매 사용 시 MP 전회복");

        b.units[u].off.level = 50;
        b.inventory.push((103, 1));
        assert!(b.tool_refusal(0, u).is_some(), "Lv50 부대에는 경험의 열매 사용 불가");
    }

    #[test]
    fn menu_pos_strat_scroll_and_naval_boat_rendering() {
        let Some(mut b) = test_battle() else { return };
        let (lx, ly) = (b.cols - 1, b.rows - 1);
        let u = spawn(&mut b, 0, Side::Player, 27, 45, lx, ly);
        b.focus(lx, ly);
        let h = b.menu_items(u).len() as i32 * 30 + 4;
        let (bx, by) = b.menu_pos(u);
        assert!(bx >= 4 && bx + 120 <= 636, "우측 끝 부대 명령창 가로 범위 초과: bx={bx}");
        assert!(by >= TOP_BAR + 4 && by + h <= 480 - 6, "최하단 부대 명령창 세로 잘림: by={by}, h={h}");

        // 28개 책략 목록: 방향키·터치 드래그·스크롤바로 전 항목 스크롤 및 선택 가능 검증
        let list: Vec<u8> = (0..28u8).collect();
        b.phase = Phase::StratList { unit: u, from: (b.units[u].x, b.units[u].y), list: list.clone() };
        b.list_top = 0;
        b.list_sel = 0;
        let cam_before = b.cam;
        let cur_before = b.cursor;
        for _ in 0..15 {
            b.update_player(&Input { pressed: key::DOWN, held: key::DOWN, ..Default::default() });
        }
        assert_eq!(b.list_sel, 15);
        assert_eq!(b.list_top, 4, "16번째 항목 선택 시 스크롤 위치가 4로 따라와야 함");
        assert_eq!(b.cam, cam_before, "목록 조작 중 전장 카메라가 움직이면 안 됨");
        assert_eq!(b.cursor, cur_before, "목록 조작 중 전장 커서가 움직이면 안 됨");

        // 터치·마우스 드래그: 목록 중앙을 누르고 위로 120px(5줄 분량) 끌었다가 놓으면 선택 없이 스크롤만 이동
        let (sbx, sby, _, _) = b.strat_box(list.len());
        let start_y = sby + 30 + 5 * LIST_ROW_H + 10;
        b.update_player(&Input {
            mouse: Some((sbx + 80, start_y)),
            click: true,
            pressed: key::DECIDE,
            held: key::DECIDE,
            ..Default::default()
        });
        b.update_player(&Input {
            mouse: Some((sbx + 80, start_y - 5 * LIST_ROW_H)),
            held: key::DECIDE,
            ..Default::default()
        });
        b.update_player(&Input {
            mouse: Some((sbx + 80, start_y - 5 * LIST_ROW_H)),
            ..Default::default()
        });
        assert_eq!(b.list_top, 9, "위로 5줄 드래그 시 list_top=9 로 스크롤되어야 함");
        assert!(matches!(b.phase, Phase::StratList { .. }), "드래그 후 손을 뗐을 때 실수로 책략이 선택되면 안 됨");

        // 수전 선박 렌더링 (대하 terrain=13): MARK.E5 를 읽어들여 4방향 모두 목선 픽셀이 그려지는지 검증
        let data_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        if let Ok(mark) = std::fs::read(data_dir.join("MARK.E5")) {
            b.mark = mark.into();
            b.units[u].x = 2;
            b.units[u].y = 2;
            b.units[u].px = (2 * CELL) as f32;
            b.units[u].py = (2 * CELL) as f32;
            b.units[u].fade = 16;
            b.units[u].sprite = Some(Rc::new(Pic { w: 48, h: 48 * 11, px: vec![18; 48 * 48 * 11] }));
            b.cam = (0, 0);
            b.phase = Phase::PlayerIdle;
            let idx = (2 * b.cols + 2) as usize;
            for dir in 0..4u8 {
                b.units[u].dir = dir;
                b.terrain[idx] = 0;
                let mut scr_land = Screen::default();
                b.render(&mut scr_land, None, 0);
                b.terrain[idx] = 13; // 대하(수전 물 지형)
                let mut scr_water = Screen::default();
                b.render(&mut scr_water, None, 0);
                let mut diff = 0usize;
                for yy in 0..48usize {
                    for xx in 0..48usize {
                        let p = (2 * 48 + yy) * 640 + (2 * 48 + xx);
                        if scr_land.px[p] != scr_water.px[p] {
                            diff += 1;
                        }
                    }
                }
                assert!(diff > 300, "대하(13) 위 방향 {dir} 에서 선박·선체 마스크가 렌더링되어야 함 (diff={diff})");
            }
        }
    }

    #[test]
    fn pre_battle_deploy_swap_random_default_and_fixed_rules() {
        let Some(mut b) = test_battle() else { return };
        // 조조(0, 고정) · 하후돈(1, 필수 고정) · 장료(2, 자유) · 곽가(22, 자유) · 악진(10, 원군 자유) · 유엽(24, 포차 자유) + 빈 6번 슬롯
        let u_cao = spawn(&mut b, 0, Side::Player, 0, 20, 2, 2);
        let u_xia = spawn(&mut b, 1, Side::Player, 9, 20, 3, 2);
        let u_zl = spawn(&mut b, 2, Side::Player, 9, 20, 4, 2);
        let u_gj = spawn(&mut b, 22, Side::Player, 27, 20, 5, 2);
        let u_yj = spawn(&mut b, 10, Side::Player, 3, 20, 1, 8);
        let u_ly = spawn(&mut b, 24, Side::Player, 15, 20, 6, 2); // 경포차(15)
        b.units[u_zl].dir = 2;
        b.units[u_gj].dir = 3;
        b.units[u_yj].visible = false; // 나중에 op4c 로 등장하는 원군 자리
        b.units[u_yj].dir = 1;
        b.sortie = vec![0, 1, 2, 22, 10, 24];
        b.slot_used[6] = true;
        b.slot_pos[6] = (7, 2);
        b.slot_dir[6] = 0;

        assert!(b.start_deploy(&[1], 7), "자유 배치 가능 장수가 있으므로 Phase::Deploy 로 진입해야 함");
        assert_eq!(b.phase, Phase::Deploy);
        assert_eq!(b.deploy_slots.len(), 7);
        assert!(b.deploy_slots[0].fixed && b.deploy_slots[1].fixed, "조조와 필수 출진 장수는 고정");
        assert!(b.deploy_slots[2..].iter().all(|s| !s.fixed), "나머지 자리(원군·빈칸 포함)는 자유 배치");

        // 고정 장수 스왑 거부 확인
        assert!(!b.try_swap_deploy(0, 2));
        assert!(!b.try_swap_deploy(1, 3));
        assert_eq!((b.units[u_cao].x, b.units[u_cao].y), (2, 2));
        assert_eq!((b.units[u_xia].x, b.units[u_xia].y), (3, 2));

        // 장료(2번 슬롯: (4,2) dir=2) ↔ 곽가(3번 슬롯: (5,2) dir=3) 직접 교체
        assert!(b.try_swap_deploy(2, 3));
        assert_eq!((b.units[u_zl].x, b.units[u_zl].y, b.units[u_zl].dir), (5, 2, 3));
        assert_eq!((b.units[u_gj].x, b.units[u_gj].y, b.units[u_gj].dir), (4, 2, 2));
        assert_eq!(b.sortie[2], 22);
        assert_eq!(b.sortie[3], 2);

        // 곽가(현재 2번 슬롯, 지상) ↔ 악진(4번 슬롯, 원군 숨김) 교체 시 가시성 및 출진 슬롯 동기화
        assert!(b.try_swap_deploy(2, 4));
        assert!(!b.units[u_gj].visible && (b.units[u_gj].x, b.units[u_gj].y) == (1, 8));
        assert!(b.units[u_yj].visible && (b.units[u_yj].x, b.units[u_yj].y) == (4, 2));
        assert_eq!(b.sortie[4], 22);

        // 지형 제한 확인: (7, 2) 빈 슬롯을 바위산(지형 5)으로 만들면 포차(유엽)는 이동 불가
        let mtn_idx = (2 * b.cols + 7) as usize;
        b.terrain[mtn_idx] = 5;
        assert!(!b.try_swap_deploy(5, 6), "포차는 바위산 지형 슬롯에 배치될 수 없음");
        b.terrain[mtn_idx] = 0;
        assert!(b.try_swap_deploy(5, 6), "평지 빈 슬롯으로는 자유 이동 가능");
        assert_eq!((b.units[u_ly].x, b.units[u_ly].y), (7, 2));
        assert_eq!(b.sortie[5], usize::MAX);
        assert_eq!(b.sortie[6], 24);

        // 랜덤 배치: 조조·하후돈은 그대로 고정되고 비고정 슬롯들이 섞임
        let before_rand: Vec<Option<usize>> = b.deploy_slots.iter().map(|s| s.cur_person).collect();
        b.anim_tick = 77;
        b.randomize_deploy();
        assert_eq!(b.deploy_slots[0].cur_person, Some(0));
        assert_eq!(b.deploy_slots[1].cur_person, Some(1));
        let after_rand: Vec<Option<usize>> = b.deploy_slots.iter().map(|s| s.cur_person).collect();
        assert_ne!(before_rand, after_rand, "랜덤 배치 시 비고정 배치가 변경되어야 함");

        // 기본 배치 복원: 원래 출진 순서·좌표·숨김 상태로 100% 복원
        b.reset_deploy_default();
        assert_eq!(&b.sortie[..6], &[0, 1, 2, 22, 10, 24]);
        assert_eq!((b.units[u_zl].x, b.units[u_zl].y, b.units[u_zl].visible), (4, 2, true));
        assert_eq!((b.units[u_yj].x, b.units[u_yj].y, b.units[u_yj].visible), (1, 8, false));

        // 전투 시작 확정 시 작전개시 연출 및 1턴 진입
        b.pending_intro = true;
        b.intro_mask = Some(crate::engine::duel::Mask { w: 64, h: 16, px: vec![1; 64 * 16], text: "작전개시".into(), size: 48 });
        b.finish_deploy();
        assert!(b.deploy_slots.is_empty());
        assert_eq!(b.intro, Some(0));
        assert_eq!(b.phase, Phase::TurnBanner { t: 0, side: Side::Player });
    }

    #[test]
    fn bottom_ui_never_overlaps_menu_selectable_tiles_or_popups() {
        let Some(mut b) = test_battle() else { return };
        b.cols = 16;
        b.rows = 14;
        b.terrain = vec![0; (16 * 14) as usize];
        b.overlay = vec![0xFF; (16 * 14) as usize];
        b.minimap = Some(Rc::new(Pic { w: 16 * 6, h: 14 * 6, px: vec![1; 16 * 6 * 14 * 6] }));
        b.show_minimap = true;

        let u = spawn(&mut b, 22, Side::Player, 27, 30, 0, 13); // 책사(곽가, 책략 다수 보유)
        let _foe = spawn(&mut b, 80, Side::Enemy, 3, 20, 1, 13);

        // 1) 화면 우하단 끝 경계 픽셀(640, 480) 클릭 시 맵 밖(cols, rows)이 아닌 마지막 칸으로 정확히 변환
        b.cam = (b.cols * CELL - 640, b.rows * CELL - 480);
        assert_eq!(b.cell_at_screen(640, 480), (b.cols - 1, b.rows - 1));

        // 2) 모든 칸 좌표에서 Phase::Menu 의 명령창(120×154)과 부대 정보창(404×96)이 단 1px 도 겹치지 않는지 전수 검증
        for y in 0..b.rows {
            for x in 0..b.cols {
                b.units[u].x = x;
                b.units[u].y = y;
                b.focus(x, y);
                b.phase = Phase::Menu { unit: u, from: (x, y) };
                let (mx, my) = b.menu_pos(u);
                let mh = b.menu_items(u).len() as i32 * 30 + 4;
                assert!(mx >= 4 && mx + 120 <= 636 && my >= TOP_BAR + 4 && my + mh <= 474);
                let (ubx, uby) = b.unit_box_pos(u).expect("Phase::Menu 에서 부대 정보창 표시");
                let inter_x = mx < ubx + 404 && mx + 120 > ubx;
                let inter_y = my < uby + 96 && my + mh > uby;
                assert!(
                    !(inter_x && inter_y),
                    "부대({x},{y}) cam={:?} 에서 명령창({mx},{my},120,{mh})과 정보창({ubx},{uby},404,96)이 겹침",
                    b.cam
                );
                assert!(b.minimap_rect().is_none(), "Phase::Menu 중에는 미니맵이 명령창을 가리지 않아야 함");
            }
        }

        // 3) 최하단 좌측(0, 13)에서 이동/공격/책략 대상 칸 선택 시 정보창이 상단으로 비켜서서 모든 선택 가능 칸이 100% 노출됨
        b.units[u].x = 0;
        b.units[u].y = 13;
        b.focus(0, 13);
        let reach = b.reachable(u);
        b.phase = Phase::Selected { unit: u, cells: reach.clone() };
        if let Some((ubx, uby)) = b.unit_box_pos(u) {
            assert_eq!((ubx, uby), (0, TOP_BAR + 4), "좌하단 부대 선택 시 정보창이 좌상단으로 이동해야 함");
            for &(cx, cy) in &reach {
                let (tx, ty) = (cx * CELL - b.cam.0, cy * CELL - b.cam.1);
                let hit = tx + CELL > ubx && tx < ubx + 404 && ty + CELL > uby && ty < uby + 96;
                assert!(!hit, "이동 가능 칸({cx},{cy})이 정보창({ubx},{uby})에 가려짐");
            }
        }

        // 4) 최하단 부대의 명령창에서 '책략' 위를 누른 채 손가락이 18px 흔들려도 카메라가 끌리지 않고 책략 목록이 열림
        b.phase = Phase::Menu { unit: u, from: (0, 13) };
        let (mx, my) = b.menu_pos(u);
        let strat_y = my + 2 + 1 * 30 + 6; // 두 번째 줄 '책략'
        let cam0 = b.cam;
        b.update_player(&Input { mouse: Some((mx + 40, strat_y)), click: true, pressed: key::DECIDE, held: key::DECIDE, ..Default::default() });
        b.update_player(&Input { mouse: Some((mx + 44, strat_y + 18)), held: key::DECIDE, ..Default::default() });
        b.update_player(&Input { mouse: Some((mx + 44, strat_y + 18)), ..Default::default() });
        assert_eq!(b.cam, cam0, "명령창 내부 터치 중 전장 카메라가 끌리면 안 됨");
        assert!(matches!(b.phase, Phase::StratList { .. }), "최하단 명령창에서 손가락 미세 흔들림 후에도 책략 창이 열려야 함");
        assert!(b.unit_box_pos(u).is_none(), "책략 목록 팝업 중에는 하단 정보창이 숨겨져 겹치지 않아야 함");
        assert!(b.minimap_rect().is_none(), "책략 목록 팝업 중에는 미니맵이 숨겨져야 함");

        // 5) 12개 이하(비스크롤) 책략 목록에서 손가락이 14px 흔들려도 클릭이 씹히지 않고 책략 대상 선택으로 진입
        let short_list: Vec<u8> = b.known_strategies(u).into_iter().take(6).collect();
        if let Some(&first_sid) = short_list.first() {
            b.units[u].mp = 999;
            b.weather_pos = 0; // 맑음 보장
            b.phase = Phase::StratList { unit: u, from: (0, 13), list: short_list.clone() };
            b.list_top = 0;
            b.list_sel = 0;
            let (sbx, sby, _, _) = b.strat_box(short_list.len());
            let row0_y = sby + 30 + 4;
            b.update_player(&Input { mouse: Some((sbx + 60, row0_y)), click: true, pressed: key::DECIDE, held: key::DECIDE, ..Default::default() });
            b.update_player(&Input { mouse: Some((sbx + 60, row0_y + 14)), held: key::DECIDE, ..Default::default() });
            b.update_player(&Input { mouse: Some((sbx + 60, row0_y + 14)), ..Default::default() });
            assert!(
                matches!(b.phase, Phase::StratTarget { sid, .. } if sid == first_sid),
                "비스크롤 책략 목록에서 미세 이동 후 손을 뗐을 때 책략이 정상 선택되어야 함: {:?}",
                b.phase
            );
        }
    }
}
