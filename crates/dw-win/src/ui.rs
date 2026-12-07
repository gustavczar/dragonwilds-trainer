//! In-game overlay. While the trainer boots, a card in the top-right corner shows
//! each step; once it is ready, `Esc` shows an icon there and clicking it opens
//! the trainer panel. The icon hides again when the game hides its cursor
//! (back to gameplay). Colours and shapes follow `assets/banner.svg`.

use crate::{backup, game, hotkeys, settings};
use dw_core::catalog::{self, Cat, Entry, Tag, ENTRIES};
use dw_core::features::Lang;
use dw_core::spawn::{LEVELS, MAX_SPAWN_COUNT, RADIUS_M, UNITS_PER_METRE};
use dw_core::{Action, ItemEntry, Toggles, Zone};
use hudhook::imgui::{Condition, Context, FontConfig, FontGlyphRanges, FontSource, Io, Key, MouseButton,
    ProgressBar, SliderFlags, StyleColor, StyleVar, Ui, WindowFlags};
use hudhook::{ImguiRenderLoop, MessageFilter, RenderContext};
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorInfo, CURSORINFO, CURSOR_SHOWING};

/// After `Esc`, how long the game gets to show its cursor before the icon gives up.
const CURSOR_GRACE: Duration = Duration::from_millis(600);
/// How long the card stays up after the trainer is ready, or after it failed.
const READY_CARD: Duration = Duration::from_secs(10);
const FAILED_CARD: Duration = Duration::from_secs(45);
const ITEM_REFRESH: Duration = Duration::from_secs(3);

// Banner palette.
const BG: [f32; 4] = rgb(0x15120f, 0.96);
const TITLE: [f32; 4] = rgb(0x231c16, 1.0);
const RAIL: [f32; 4] = rgb(0x1b1713, 1.0);
const ROW_HOVER: [f32; 4] = rgb(0x201a15, 1.0);
const LINE: [f32; 4] = rgb(0x3a3127, 1.0);
const TEXT: [f32; 4] = rgb(0xd9cfc1, 1.0);
const TEXT_OFF: [f32; 4] = rgb(0xa39888, 1.0);
const MUTED: [f32; 4] = rgb(0x7d7366, 1.0);
const BOX_OFF: [f32; 4] = rgb(0x6b5f52, 1.0);
const EMBER: [f32; 4] = rgb(0xe0782f, 1.0);
const EMBER_HOVER: [f32; 4] = rgb(0xf08a42, 1.0);
const INK: [f32; 4] = rgb(0x1b140f, 1.0);
const ICON_BG: [f32; 4] = rgb(0x2a221b, 1.0);
const MOSS: [f32; 4] = rgb(0x8fc0a1, 1.0);
const AMBER: [f32; 4] = rgb(0xf0b04a, 1.0);
const RED: [f32; 4] = rgb(0xe06a4f, 1.0);

const fn rgb(hex: u32, a: f32) -> [f32; 4] {
    [((hex >> 16) & 0xff) as f32 / 255.0, ((hex >> 8) & 0xff) as f32 / 255.0, (hex & 0xff) as f32 / 255.0, a]
}

/// Boot steps, in order. The card shows the first four as a progress bar.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd)]
pub enum Stage {
    Engine,
    Menu,
    Reading,
    Hooking,
    Ready,
    Failed,
}

static STAGE: AtomicU8 = AtomicU8::new(Stage::Engine as u8);
/// Milliseconds since boot when the current stage began.
static STAGE_AT: AtomicU64 = AtomicU64::new(0);
static FAILURE: Mutex<String> = Mutex::new(String::new());

fn boot() -> Instant {
    static BOOT: OnceLock<Instant> = OnceLock::new();
    *BOOT.get_or_init(Instant::now)
}

fn current() -> Stage {
    match STAGE.load(Ordering::Relaxed) {
        0 => Stage::Engine,
        1 => Stage::Menu,
        2 => Stage::Reading,
        3 => Stage::Hooking,
        4 => Stage::Ready,
        _ => Stage::Failed,
    }
}

fn in_stage() -> Duration {
    boot().elapsed().saturating_sub(Duration::from_millis(STAGE_AT.load(Ordering::Relaxed)))
}

pub fn stage(s: Stage) {
    STAGE_AT.store(boot().elapsed().as_millis() as u64, Ordering::Relaxed);
    STAGE.store(s as u8, Ordering::Relaxed);
}

pub fn fail(reason: &str) {
    *FAILURE.lock().unwrap_or_else(|e| e.into_inner()) = reason.to_string();
    stage(Stage::Failed);
}

/// Bar position: whole steps done, plus an eased share of the running one.
/// The share never reaches the next step, so the bar only fills when it is real.
fn progress(s: Stage, t: f32) -> f32 {
    let (done, part) = match s {
        Stage::Engine => (0.0, 0.0),
        Stage::Menu => (1.0, (t / 20.0).min(0.95)), // the fixed 20 s wait
        Stage::Reading => (2.0, 0.9 * (1.0 - (-t / 15.0).exp())),
        Stage::Hooking => (3.0, (t / 6.0).min(0.95)),
        Stage::Ready | Stage::Failed => (4.0, 0.0),
    };
    (done + part) / 4.0
}

fn step_label(s: Stage, lang: Lang) -> &'static str {
    match (s, lang) {
        (Stage::Engine, Lang::PtBr) => "Procurando o motor do jogo",
        (Stage::Engine, Lang::En) => "Finding the game engine",
        (Stage::Menu, Lang::PtBr) => "Esperando o menu do jogo",
        (Stage::Menu, Lang::En) => "Waiting for the main menu",
        (Stage::Reading, Lang::PtBr) => "Lendo os dados do jogo",
        (Stage::Reading, Lang::En) => "Reading the game data",
        (Stage::Hooking, Lang::PtBr) => "Conectando ao jogo",
        (Stage::Hooking, Lang::En) => "Hooking into the game",
        (Stage::Ready, Lang::PtBr) => "Pronto",
        (Stage::Ready, Lang::En) => "Ready",
        (Stage::Failed, Lang::PtBr) => "Não carregou",
        (Stage::Failed, Lang::En) => "Did not load",
    }
}

fn localized(lang: Lang, en: &'static str, pt_br: &'static str) -> &'static str {
    match lang {
        Lang::En => en,
        Lang::PtBr => pt_br,
    }
}

struct ItemRow {
    entry: ItemEntry,
    label: String,
    search_name: String,
}

struct SpawnControls {
    search: String,
    selected_class: Option<u64>,
    count: u8,
    level: i32,
    clear_radius: u16,
    zone_name: String,
    zone_radius: u16,
}

impl Default for SpawnControls {
    fn default() -> Self {
        Self {
            search: String::new(),
            selected_class: None,
            count: 1,
            level: *LEVELS.start(),
            clear_radius: 30,
            zone_name: String::new(),
            zone_radius: 30,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActionView {
    World,
    Items,
    Spawn,
    Unlock,
    Dev,
}

impl ActionView {
    const ALL: [Self; 5] = [Self::World, Self::Items, Self::Spawn, Self::Unlock, Self::Dev];

    fn label(self, lang: Lang) -> &'static str {
        let (en, pt) = match self {
            Self::World => ("World", "Mundo"),
            Self::Items => ("Items", "Itens"),
            Self::Spawn => ("Spawn", "Spawn"),
            Self::Unlock => ("Unlock", "Desbloquear"),
            Self::Dev => ("Dev", "Dev"),
        };
        localized(lang, en, pt)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    OnNow,
    Switches(Cat),
    Actions(ActionView),
}

impl Default for View {
    fn default() -> Self {
        Self::Switches(Cat::Survival)
    }
}

struct ActionRow(Action, &'static str, &'static str, &'static str, &'static str);

impl ActionRow {
    fn label(&self, lang: Lang) -> &'static str {
        localized(lang, self.1, self.2)
    }

    fn hint(&self, lang: Lang) -> &'static str {
        localized(lang, self.3, self.4)
    }
}

fn actions(view: ActionView) -> &'static [ActionRow] {
    match view {
        ActionView::World => &[
            ActionRow(Action::TeleportToWaypoint, "Teleport to map waypoint", "Teleportar para o marcador do mapa", "Goes to the point marked on the map.", "Vai até o ponto marcado no mapa."),
            ActionRow(Action::RevealMap, "Reveal the whole map", "Revelar o mapa inteiro", "Clears the fog from every region.", "Tira a névoa de todas as regiões."),
            ActionRow(Action::ClearWeather, "Clear weather", "Tempo limpo", "Sunny now, and the weather stops changing.", "Sol agora, e o clima para de mudar."),
            ActionRow(Action::GrowCrops, "Grow crops now", "Crescer plantação agora", "Nearby crops finish growing.", "Toda plantação próxima termina de crescer."),
        ],
        ActionView::Items | ActionView::Spawn => &[],
        ActionView::Unlock => &[
            ActionRow(Action::UnlockMounts, "Unlock mounts", "Desbloquear montarias", "Every mount becomes available.", "Todas as montarias ficam disponíveis."),
            ActionRow(Action::UnlockRecipes, "Unlock recipes", "Desbloquear receitas", "Only recipes the save recognizes.", "Só as receitas que o save reconhece."),
            ActionRow(Action::UnlockBuildings, "Unlock building pieces", "Desbloquear peças de construção", "Every piece the save recognizes.", "Todas as peças que o save reconhece."),
            ActionRow(Action::MaxSkills, "Max all skills", "Elevar habilidades ao nível máximo", "Every skill at its maximum level.", "Todas as habilidades no nível máximo."),
            ActionRow(Action::UnlockSpells, "Unlock spells", "Desbloquear feitiços", "Every spell the save recognizes.", "Todos os feitiços que o save reconhece."),
            ActionRow(Action::UnlockShrines, "Unlock health shrines", "Desbloquear santuários de vida", "Activates the world's shrines.", "Ativa os santuários do mundo."),
            ActionRow(Action::MaxVendorReputation, "Max vendor reputation", "Reputação máxima com vendedores", "Every vendor at the top level.", "Todos os vendedores no nível máximo."),
            ActionRow(Action::UnlockJournal, "Unlock journal", "Desbloquear diário", "Journal entries the save recognizes.", "Entradas do diário que o save reconhece."),
            ActionRow(Action::ActivateKebbitBurrows, "Activate kebbit burrows", "Ativar tocas de kebbit", "Every burrow becomes a teleport point.", "Todas as tocas viram ponto de teleporte."),
        ],
        ActionView::Dev => &[
            ActionRow(Action::GearKit { tier: 1 }, "Get gear kit", "Receber kit de equipamento", "A full set of the chosen tier, in the backpack.", "Equipamento completo do tier escolhido, na mochila."),
            ActionRow(Action::PhotoMode, "Photo mode", "Modo foto", "Free camera, no interface.", "Câmera livre, sem interface."),
            ActionRow(Action::EnemyHealthBars, "Enemy health bars", "Barra de vida dos inimigos", "Shows health above enemies.", "Mostra a vida acima dos inimigos."),
        ],
    }
}

#[derive(Default)]
pub struct Panel {
    icon: bool,
    open: bool,
    esc_down: bool,
    cursor_seen: bool,
    shown_at: Option<Instant>,
    /// Indexes into the font atlas (FontId is not Send): regular, semibold, small.
    fonts: Option<(usize, usize, usize)>,
    scale: f32,
    view: View,
    search: String,
    search_active: bool,
    reset_scroll: bool,
    capturing: Option<&'static str>,
    toasts: Vec<(hotkeys::Fired, Instant)>,
    profile: Option<usize>,
    editing_profile: bool,
    focus_profile_name: bool,
    profile_name: String,
    items: Vec<ItemRow>,
    items_checked_at: Option<Instant>,
    item_search: String,
    selected_item: Option<u64>,
    item_quantity: i32,
    spawn: SpawnControls,
    pending_unlock: Option<Action>,
    backup_error: Option<String>,
    /// Gear preset tier picked in the Dev tab (0 until touched, shown as 1).
    gear_tier: i32,
}

fn cursor_showing() -> bool {
    // SAFETY: CURSORINFO is a plain Win32 output struct, with cbSize set below.
    let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..unsafe { std::mem::zeroed() } };
    // SAFETY: cbSize is set, as the API requires.
    unsafe { GetCursorInfo(&mut ci) != 0 && ci.flags & CURSOR_SHOWING != 0 }
}

impl Panel {
    /// Returns true when Escape belongs to the search field.
    fn update_visibility(&mut self) -> bool {
        // SAFETY: plain Win32 getter.
        let esc = unsafe { GetAsyncKeyState(VK_ESCAPE as i32) } as u16 & 0x8000 != 0;
        let pressed = esc && !self.esc_down;
        let local_escape = self.open && (self.search_active || self.capturing.is_some());
        if pressed && !local_escape {
            self.icon = !self.icon;
            self.open = false;
            self.cursor_seen = false;
            self.shown_at = Some(Instant::now());
        }
        self.esc_down = esc;
        if self.icon {
            if cursor_showing() {
                self.cursor_seen = true;
            } else if self.cursor_seen || self.shown_at.is_some_and(|t| t.elapsed() > CURSOR_GRACE) {
                self.icon = false;
                self.open = false;
            }
        }
        pressed && self.open && self.search_active && self.capturing.is_none()
    }

    fn bold<'u>(&self, ui: &'u Ui) -> Option<hudhook::imgui::FontStackToken<'u>> {
        let (_, b, _) = self.fonts?;
        ui.fonts().fonts().get(b).map(|&id| ui.push_font(id))
    }

    fn small<'u>(&self, ui: &'u Ui) -> Option<hudhook::imgui::FontStackToken<'u>> {
        let (_, _, small) = self.fonts?;
        ui.fonts().fonts().get(small).map(|&id| ui.push_font(id))
    }

    fn items_view(&mut self, ui: &Ui, lang: Lang) {
        if self.items_checked_at.is_none_or(|t| t.elapsed() >= ITEM_REFRESH) {
            self.items = game::items().into_iter().map(|entry| {
                let label = entry.label.clone().unwrap_or_else(|| entry.name.strip_prefix("ITEM_").unwrap_or(&entry.name).replace('_', " "));
                let search_name = format!("{label} {}", entry.name).to_lowercase().replace('_', " ");
                ItemRow { entry, label, search_name }
            }).collect();
            self.items_checked_at = Some(Instant::now());
            if self.selected_item.is_some_and(|id| !self.items.iter().any(|row| row.entry.data == id)) {
                self.selected_item = None;
            }
        }
        if self.items.is_empty() {
            ui.text_colored(TEXT_OFF, localized(lang, "Load your world first", "Carregue o seu mundo primeiro"));
            return;
        }

        ui.set_next_item_width(-1.0);
        ui.input_text("##item-search", &mut self.item_search)
            .hint(localized(lang, "Search items", "Buscar itens"))
            .build();
        let search = self.item_search.to_lowercase().replace('_', " ");
        let height = (12.0 * ui.text_line_height_with_spacing())
            .min((ui.content_region_avail()[1] - 62.0 * self.scale).max(50.0 * self.scale));
        ui.child_window("##item-list").size([0.0, height]).border(true).build(|| {
            for row in self.items.iter().filter(|row| row.search_name.contains(&search)) {
                let item = row.entry.data;
                let _id = ui.push_id_usize(item as usize);
                if ui.selectable_config(&row.label).selected(self.selected_item == Some(item)).build() {
                    self.selected_item = Some(item);
                    self.item_quantity = row.entry.max_stack;
                }
                if ui.is_item_hovered() {
                    ui.tooltip_text(&row.entry.name);
                }
            }
        });

        let mut quantity = self.item_quantity.clamp(1, 9999);
        ui.set_next_item_width(96.0 * self.scale);
        ui.input_int(localized(lang, "Quantity###item-quantity", "Quantidade###item-quantity"), &mut quantity).build();
        self.item_quantity = quantity.clamp(1, 9999);
        ui.same_line();
        let _disabled = ui.begin_disabled(self.selected_item.is_none());
        if let (true, Some(item)) = (ui.button(localized(lang, "Add", "Adicionar")), self.selected_item) {
            game::request(Action::AddItem { item, count: self.item_quantity });
        }
    }

    fn spawn_view(&mut self, ui: &Ui, s: &mut settings::Settings) -> bool {
        let lang = s.lang;
        let k = self.scale;
        self.group_label(ui, localized(lang, "Creatures", "Criaturas"));
        ui.set_next_item_width(-1.0);
        ui.input_text("##creature-search", &mut self.spawn.search)
            .hint(localized(lang, "Search creatures", "Buscar criaturas"))
            .build();
        let classes = game::ai_classes();
        if self.spawn.selected_class.is_some_and(|class| !classes.iter().any(|entry| entry.class == class)) {
            self.spawn.selected_class = None;
        }
        if classes.is_empty() {
            self.empty_message(ui, localized(lang,
                "No creatures loaded yet. The list fills as the game loads creatures around you.",
                "Nenhuma criatura carregada ainda. A lista enche conforme o jogo carrega criaturas perto de você."));
        } else {
            let search = catalog::fold(self.spawn.search.trim());
            let height = 6.0 * ui.text_line_height_with_spacing();
            ui.child_window("##creature-list").size([0.0, height]).border(true).build(|| {
                let mut found = false;
                for entry in &classes {
                    let label = entry.label();
                    if !search.is_empty() && !catalog::fold(&label).contains(&search)
                        && !catalog::fold(&entry.name).contains(&search)
                    {
                        continue;
                    }
                    found = true;
                    let _id = ui.push_id_usize(entry.class as usize);
                    if ui.selectable_config(&label).selected(self.spawn.selected_class == Some(entry.class)).build() {
                        self.spawn.selected_class = Some(entry.class);
                    }
                    if ui.is_item_hovered() {
                        ui.tooltip_text(&entry.name);
                    }
                }
                if !found {
                    ui.text_colored(TEXT_OFF, localized(lang, "No matching creatures", "Nenhuma criatura encontrada"));
                }
            });
        }

        ui.set_next_item_width(80.0 * k);
        ui.slider_config(localized(lang, "Count###spawn-count", "Quantidade###spawn-count"), 1, MAX_SPAWN_COUNT)
            .flags(SliderFlags::ALWAYS_CLAMP).build(&mut self.spawn.count);
        ui.same_line();
        ui.set_next_item_width(80.0 * k);
        ui.slider_config(localized(lang, "Level###spawn-level", "Nível###spawn-level"), *LEVELS.start(), *LEVELS.end())
            .flags(SliderFlags::ALWAYS_CLAMP).build(&mut self.spawn.level);
        ui.same_line();
        {
            let _disabled = ui.begin_disabled(self.spawn.selected_class.is_none());
            if let (true, Some(class)) = (ui.button(ActionView::Spawn.label(lang)), self.spawn.selected_class) {
                game::request(Action::SpawnAi { class, count: self.spawn.count, level: self.spawn.level });
            }
        }

        ui.separator();
        ui.set_next_item_width(110.0 * k);
        radius_control(ui, localized(lang, "Radius###clear-radius", "Raio###clear-radius"), &mut self.spawn.clear_radius);
        ui.same_line();
        if ui.button(localized(lang, "Remove monsters nearby", "Remover monstros perto")) {
            game::request(Action::ClearAiNearby { radius_m: self.spawn.clear_radius });
        }
        self.action_outcome(ui, lang, Some(ActionView::Spawn));

        ui.separator();
        self.spawn_zones(ui, s)
    }

    fn spawn_zones(&mut self, ui: &Ui, s: &mut settings::Settings) -> bool {
        let lang = s.lang;
        let mut changed = false;
        self.group_label(ui, localized(lang, "Zones", "Zonas"));
        for id in ["no_wild_spawns", "safe_zones"] {
            if let Some(entry) = catalog::find(id) {
                changed |= self.switch_row(ui, s, entry);
            }
        }

        ui.spacing();
        let default_name = format!("{} {}", localized(lang, "Zone", "Zona"), s.zones.len() + 1);
        ui.set_next_item_width(-1.0);
        ui.input_text("##zone-name", &mut self.spawn.zone_name).hint(&default_name).build();
        ui.set_next_item_width(110.0 * self.scale);
        radius_control(ui, localized(lang, "Radius###zone-radius", "Raio###zone-radius"), &mut self.spawn.zone_radius);
        ui.same_line();
        let position = game::player_position();
        {
            let _disabled = ui.begin_disabled(position.is_none());
            if let (true, Some(center)) = (ui.button(localized(lang, "Create zone here", "Criar zona aqui")), position) {
                let name = self.spawn.zone_name.trim();
                let name = if name.is_empty() { default_name } else { name.to_owned() };
                s.zones.push(Zone { name, center, radius_m: f32::from(self.spawn.zone_radius) });
                self.spawn.zone_name.clear();
                changed = true;
            }
        }

        if !s.zones.is_empty() && !s.toggles.safe_zones {
            ui.text_colored(TEXT_OFF, localized(lang,
                "Turn on Monster-free zones to activate your zones.",
                "Ligue Zonas sem monstros para ativar suas zonas."));
        }
        let mut deleted = None;
        for (index, zone) in s.zones.iter().enumerate() {
            ui.separator();
            let _id = ui.push_id_usize(index);
            if ui.button("×##delete-zone") {
                deleted = Some(index);
            }
            if ui.is_item_hovered() {
                ui.tooltip_text(localized(lang, "Delete zone", "Excluir zona"));
            }
            ui.same_line();
            ui.text_wrapped(&zone.name);
            let radius = localized(lang, "Radius", "Raio");
            let mut details = format!("{radius} {} m", zone.radius_m);
            if let Some(p) = position {
                let distance = (p[0] - zone.center[0]).hypot(p[1] - zone.center[1]) / UNITS_PER_METRE;
                let label = localized(lang, "Distance", "Distância");
                details.push_str(&format!(" · {label} {distance:.1} m"));
                if zone.contains(p) {
                    details.push_str(localized(lang, " · Inside", " · Dentro"));
                }
            }
            let _color = ui.push_style_color(StyleColor::Text, TEXT_OFF);
            ui.text_wrapped(details);
        }
        if let Some(index) = deleted {
            s.zones.remove(index);
            changed = true;
        }
        changed
    }

    fn select_view(&mut self, view: View) {
        self.view = view;
        self.search.clear();
        self.capturing = None;
        self.pending_unlock = None;
        self.reset_scroll = true;
    }

    fn rail(&mut self, ui: &Ui, s: &settings::Settings, size: [f32; 2]) {
        let k = self.scale;
        let _bg = ui.push_style_color(StyleColor::ChildBg, RAIL);
        let _pad = ui.push_style_var(StyleVar::WindowPadding([8.0 * k, 8.0 * k]));
        let _spacing = ui.push_style_var(StyleVar::ItemSpacing([0.0, 2.0 * k]));
        ui.child_window("##rail").size(size).always_use_window_padding(true).build(|| {
            self.rail_item(ui, View::OnNow, localized(s.lang, "On now", "Ligadas"),
                on_entries(&s.toggles).count());
            ui.spacing();
            self.group_label(ui, localized(s.lang, "FEATURES", "FUNÇÕES"));
            for cat in Cat::ALL {
                let count = on_entries(&s.toggles).filter(|entry| entry.cat == cat).count();
                self.rail_item(ui, View::Switches(cat), cat.label(s.lang), count);
            }
            ui.spacing();
            self.group_label(ui, localized(s.lang, "ACTIONS", "AÇÕES"));
            for view in ActionView::ALL {
                self.rail_item(ui, View::Actions(view), view.label(s.lang), 0);
            }
        });
    }

    fn group_label(&self, ui: &Ui, label: &str) {
        let _font = self.small(ui);
        ui.text_colored(MUTED, label);
    }

    fn rail_item(&mut self, ui: &Ui, view: View, label: &str, count: usize) {
        let k = self.scale;
        let rect = Rect::new(ui.cursor_screen_pos(), [ui.content_region_avail()[0].max(1.0), 29.0 * k]);
        let _id = ui.push_id(label);
        if flat_button(ui, "##view", rect.size()) {
            self.select_view(view);
        }
        let selected = self.view == view && self.search.trim().is_empty();
        let hovered = ui.is_item_hovered();
        if selected || hovered {
            rect.fill(ui, if selected { BG } else { ROW_HOVER }, 6.0 * k);
        }
        if selected || (ui.io().nav_visible && ui.is_item_focused()) {
            rect.outline(ui, if selected { LINE } else { EMBER }, 6.0 * k);
        }

        let mut right = rect.max[0] - 6.0 * k;
        if count > 0 || view == View::OnNow {
            let _font = self.small(ui);
            let count = count.to_string();
            let width = (ui.calc_text_size(&count)[0] + 10.0 * k).max(20.0 * k);
            let badge = Rect::new([right - width, rect.min[1] + 5.0 * k], [width, 19.0 * k]);
            pill(ui, badge, &count, INK, EMBER, EMBER);
            right -= width + 5.0 * k;
        }
        rect.label(ui, label, if selected || hovered { TEXT } else { TEXT_OFF }, 7.0 * k, right);
    }

    fn main_column(&mut self, ui: &Ui, s: &mut settings::Settings, height: f32, clear_search: bool) -> bool {
        let k = self.scale;
        let mut changed = false;
        ui.child_window("##main").size([0.0, height]).scroll_bar(false)
            .always_use_window_padding(true).build(|| {
                let clear_search = clear_search || (self.search_active && ui.is_key_pressed_no_repeat(Key::Escape));
                if ui.io().key_ctrl && ui.is_key_pressed_no_repeat(Key::F) {
                    ui.set_keyboard_focus_here();
                }
                ui.set_next_item_width(-1.0);
                let search_changed = {
                    let _pad = ui.push_style_var(StyleVar::FramePadding([10.0 * k, 6.0 * k]));
                    ui.input_text("##search", &mut self.search)
                        .hint(localized(s.lang, "Search features…", "Buscar função…"))
                        .build()
                };
                self.search_active = ui.is_item_active();
                if clear_search {
                    self.search.clear();
                }
                if search_changed || clear_search {
                    self.reset_scroll = true;
                    self.capturing = None;
                }
                if self.search.is_empty() && !self.search_active {
                    let [right, bottom] = ui.item_rect_max();
                    let top = ui.item_rect_min()[1];
                    let _font = self.small(ui);
                    let badge = Rect::new([right - 56.0 * k, top + (bottom - top - 19.0 * k) / 2.0],
                        [50.0 * k, 19.0 * k]);
                    pill(ui, badge, "Ctrl+F", TEXT_OFF, BG, LINE);
                }
                ui.separator();
                let _pad = ui.push_style_var(StyleVar::WindowPadding([0.0, 3.0 * k]));
                let _spacing = ui.push_style_var(StyleVar::ItemSpacing([8.0 * k, 3.0 * k]));
                ui.child_window("##list").always_use_window_padding(true).build(|| {
                    if std::mem::take(&mut self.reset_scroll) {
                        ui.set_scroll_y(0.0);
                    }
                    changed = self.list(ui, s);
                });
            });
        changed
    }

    fn list(&mut self, ui: &Ui, s: &mut settings::Settings) -> bool {
        let query = self.search.trim();
        if !query.is_empty() {
            let switches: Vec<_> = ENTRIES.iter().filter(|entry| entry.matches(query)).collect();
            let folded = catalog::fold(query);
            let actions_found: Vec<_> = ActionView::ALL.into_iter().flat_map(|view| {
                actions(view).iter().map(move |row| (view, row))
            }).filter(|(_, row)| {
                [Lang::En, Lang::PtBr].into_iter().any(|lang| catalog::fold(row.label(lang)).contains(&folded))
            }).collect();
            let count = switches.len() + actions_found.len();
            if count == 0 {
                let message = match s.lang {
                    Lang::En => format!("No feature matches “{query}”. Try “fly”, “critical” or “runes”."),
                    Lang::PtBr => format!("Nenhuma função com “{query}”. Tente “voo”, “crítico” ou “runas”."),
                };
                self.empty_message(ui, &message);
                return false;
            }
            let unit = match (s.lang, count) {
                (Lang::En, 1) => "result",
                (Lang::En, _) => "results",
                (Lang::PtBr, 1) => "resultado",
                (Lang::PtBr, _) => "resultados",
            };
            ui.text_colored(TEXT_OFF, format!("{count} {unit}"));
            let mut changed = false;
            for cat in Cat::ALL {
                if switches.iter().any(|entry| entry.cat == cat) {
                    self.group_label(ui, cat.label(s.lang));
                    for entry in switches.iter().filter(|entry| entry.cat == cat) {
                        changed |= self.switch_row(ui, s, entry);
                    }
                }
            }
            for view in ActionView::ALL {
                if actions_found.iter().any(|(category, _)| *category == view) {
                    self.group_label(ui, view.label(s.lang));
                    for (_, row) in actions_found.iter().filter(|(category, _)| *category == view) {
                        self.action_row(ui, s.lang, row);
                    }
                }
            }
            if !actions_found.is_empty() {
                self.action_outcome(ui, s.lang, None);
            }
            return changed;
        }

        let mut changed = false;
        match self.view {
            View::OnNow => {
                let toggles = s.toggles;
                if on_entries(&toggles).next().is_none() {
                    self.empty_message(ui, localized(s.lang,
                        "Nothing is on. Pick a category on the left or search for a feature.",
                        "Nada ligado. Escolha uma categoria à esquerda ou busque uma função."));
                } else {
                    ui.text_colored(TEXT_OFF, localized(s.lang,
                        "Everything that is on right now.", "Tudo o que está ligado agora."));
                    ui.same_line();
                    if ui.button(localized(s.lang, "Turn all off", "Desligar tudo")) {
                        for entry in on_entries(&toggles) {
                            entry.set(&mut s.toggles, false);
                        }
                        self.capturing = None;
                        return true;
                    }
                    for entry in on_entries(&toggles) {
                        changed |= self.switch_row(ui, s, entry);
                    }
                }
            }
            View::Switches(cat) => {
                for entry in ENTRIES.iter().filter(|entry| entry.cat == cat) {
                    changed |= self.switch_row(ui, s, entry);
                }
            }
            View::Actions(ActionView::Spawn) => changed |= self.spawn_view(ui, s),
            View::Actions(view) => {
                if view == ActionView::Items {
                    self.items_view(ui, s.lang);
                }
                if view == ActionView::Dev {
                    let _color = ui.push_style_color(StyleColor::Text, TEXT_OFF);
                    ui.text_wrapped(localized(s.lang,
                        "The game's own developer commands. Untested ones may do nothing.",
                        "Comandos de desenvolvedor do próprio jogo. Os não testados podem não fazer nada."));
                }
                for row in actions(view) {
                    self.action_row(ui, s.lang, row);
                }
                self.action_outcome(ui, s.lang, Some(view));
            }
        }
        changed
    }

    fn empty_message(&self, ui: &Ui, message: &str) {
        ui.dummy([0.0, 20.0 * self.scale]);
        let _color = ui.push_style_color(StyleColor::Text, TEXT_OFF);
        ui.text_wrapped(message);
    }

    /// The switch and the hotkey get separate hit areas within one highlighted row.
    fn switch_row(&mut self, ui: &Ui, s: &mut settings::Settings, entry: &Entry) -> bool {
        let k = self.scale;
        let mut on = entry.get(&s.toggles);
        let _id = ui.push_id(entry.id);
        let width = ui.content_region_avail()[0].max(2.0);
        let rect = Rect::new(ui.cursor_screen_pos(), [width, 49.0 * k]);
        let add = localized(s.lang, "+ key", "+ atalho");
        let prompt = localized(s.lang, "Press a key…", "Pressione uma tecla…");
        let mut key_name = settings::key_of(s, entry.id).map(hotkeys::name);
        let slot_width = {
            let _font = self.small(ui);
            let label = if self.capturing == Some(entry.id) { prompt } else { key_name.as_deref().unwrap_or(add) };
            (ui.calc_text_size(label)[0] + 22.0 * k).min(width * 0.40).min(160.0 * k)
        };
        let slot = Rect::new([rect.max[0] - slot_width, rect.min[1]], [slot_width, rect.size()[1]]);
        let flipped = flat_button(ui, "##switch", [width - slot_width, rect.size()[1]]);
        let switch_focused = ui.io().nav_visible && ui.is_item_focused();
        ui.same_line_with_spacing(0.0, 0.0);
        let bind_clicked = flat_button(ui, "##hotkey", slot.size());
        let slot_hovered = ui.is_item_hovered();
        let slot_focused = ui.io().nav_visible && ui.is_item_focused();
        let unbind_clicked = ui.is_item_clicked_with_button(MouseButton::Right);
        let hovered = rect.hovered(ui);
        if hovered {
            rect.fill(ui, ROW_HOVER, 6.0 * k);
        }
        if switch_focused {
            rect.outline(ui, EMBER, 6.0 * k);
        }

        let mut changed = flipped;
        if flipped {
            on = !on;
            entry.set(&mut s.toggles, on);
        }
        if bind_clicked {
            self.capturing = Some(entry.id);
        }
        if unbind_clicked && key_name.is_some() {
            settings::unbind(s, entry.id);
            if self.capturing == Some(entry.id) {
                self.capturing = None;
            }
            key_name = None;
            changed = true;
        }

        let [x, y] = rect.min;
        draw_checkbox(ui, Rect::new([x + 7.0 * k, y + 7.0 * k], [18.0 * k, 18.0 * k]), on, hovered);
        let mut label_right = slot.min[0] - 4.0 * k;
        {
            let _font = self.small(ui);
            for &tag in entry.tags.iter().rev() {
                label_right = draw_tag(ui, tag, s.lang, label_right, y + 6.0 * k, k) - 5.0 * k;
            }
            let hint_right = if self.capturing == Some(entry.id) { slot.min[0] } else { rect.max[0] };
            draw_text(ui, entry.hint(s.lang), [x + 33.0 * k, y + 28.0 * k], hint_right, TEXT_OFF);
            let badge = Rect::new([slot.min[0] + 2.0 * k, y + 6.0 * k], [(slot_width - 8.0 * k).max(1.0), 20.0 * k]);
            if self.capturing == Some(entry.id) {
                badge.label(ui, prompt, EMBER, 2.0 * k, badge.max[0]);
                draw_text(ui, localized(s.lang, "(Esc cancels)", "(Esc cancela)"),
                    [badge.min[0] + 2.0 * k, y + 27.0 * k], badge.max[0], TEXT_OFF);
            } else if let Some(name) = key_name {
                let width = (ui.calc_text_size(&name)[0] + 14.0 * k).min(badge.size()[0]);
                let badge = Rect::new([badge.max[0] - width, badge.min[1]], [width, badge.size()[1]]);
                pill(ui, badge, &name, TEXT, TITLE, if slot_hovered || slot_focused { EMBER } else { LINE });
                if slot_hovered {
                    ui.tooltip_text(format!("{name}\n{}", localized(s.lang,
                        "Click to change. Right-click to unbind.",
                        "Clique para trocar. Clique com o botão direito para remover.")));
                }
            } else if hovered || slot_focused {
                badge.label(ui, add, if slot_hovered || slot_focused { TEXT } else { TEXT_OFF },
                    (badge.size()[0] - ui.calc_text_size(add)[0] - 5.0 * k).max(0.0), badge.max[0]);
            }
        }
        draw_text(ui, entry.label(s.lang), [x + 33.0 * k, y + 5.0 * k], label_right, if on { TEXT } else { TEXT_OFF });
        changed
    }

    fn action_row(&mut self, ui: &Ui, lang: Lang, row: &ActionRow) {
        let k = self.scale;
        let _id = ui.push_id(row.1);
        let rect = Rect::new(ui.cursor_screen_pos(), [ui.content_region_avail()[0].max(1.0), 49.0 * k]);
        let [x, y] = rect.min;
        if rect.hovered(ui) {
            rect.fill(ui, ROW_HOVER, 6.0 * k);
        }
        let mut action = row.0;
        let run = localized(lang, "Run", "Executar");
        let run_width = ui.calc_text_size(run)[0] + 18.0 * k;
        let run_x = rect.max[0] - run_width - 6.0 * k;
        let mut controls_x = run_x;
        if matches!(action, Action::GearKit { .. }) {
            controls_x -= 96.0 * k;
            ui.set_cursor_screen_pos([controls_x, y + 5.0 * k]);
            let mut tier = self.gear_tier.clamp(1, 8);
            {
                let _disabled = ui.begin_disabled(matches!(self.pending_unlock, Some(Action::GearKit { .. })));
                ui.set_next_item_width(90.0 * k);
                ui.input_int("##gear-tier", &mut tier).build();
                if ui.is_item_hovered() {
                    ui.tooltip_text(localized(lang, "Gear tier (1–8)", "Tier do equipamento (1–8)"));
                }
            }
            self.gear_tier = tier.clamp(1, 8);
            action = Action::GearKit { tier: self.gear_tier as u8 };
        }
        ui.set_cursor_screen_pos([run_x, y + 5.0 * k]);
        if ui.button_with_size(run, [run_width, 25.0 * k]) {
            self.backup_error = None;
            self.pending_unlock = action.permanent().then_some(action);
            if !action.permanent() {
                game::request(action);
            }
        }

        let mut right = controls_x - 6.0 * k;
        {
            let _font = self.small(ui);
            if action.permanent() {
                right = draw_tag(ui, Tag::Save, lang, right, y + 7.0 * k, k) - 5.0 * k;
            }
            draw_text(ui, row.hint(lang), [x + 7.0 * k, y + 30.0 * k], rect.max[0] - 5.0 * k, TEXT_OFF);
        }
        draw_text(ui, row.label(lang), [x + 7.0 * k, y + 5.0 * k], right, TEXT);
        ui.set_cursor_screen_pos([x, rect.max[1]]);
        ui.dummy([0.0, 0.0]);

        if self.pending_unlock == Some(action) {
            self.confirm_action(ui, lang, action);
        }
    }

    /// A failed backup leaves the permanent action unqueued.
    fn confirm_action(&mut self, ui: &Ui, lang: Lang, action: Action) {
        let k = self.scale;
        let _border = ui.push_style_color(StyleColor::Border, rgb(0xf0b04a, 0.55));
        let _bg = ui.push_style_color(StyleColor::ChildBg, rgb(0x1e1912, 1.0));
        let _round = ui.push_style_var(StyleVar::ChildRounding(6.0 * k));
        let _padding = ui.push_style_var(StyleVar::WindowPadding([10.0 * k, 7.0 * k]));
        let _font = self.small(ui);
        let message = localized(lang,
            "This action is permanent. The trainer backs up your save first.",
            "Esta ação é permanente. O trainer faz um backup do save primeiro.");
        let wrap_width = (ui.content_region_avail()[0] - 20.0 * k).max(1.0);
        let height = ui.calc_text_size_with_opts(message, false, wrap_width)[1] + ui.frame_height_with_spacing() + 16.0 * k;
        ui.child_window("##confirm").size([0.0, height]).border(true).scroll_bar(false).build(|| {
            ui.text_wrapped(message);
            {
                let _bg = ui.push_style_color(StyleColor::Button, EMBER);
                let _hover = ui.push_style_color(StyleColor::ButtonHovered, EMBER_HOVER);
                let _text = ui.push_style_color(StyleColor::Text, INK);
                if ui.button(localized(lang, "Confirm", "Confirmar")) {
                    self.pending_unlock = None;
                    match backup::backup_saves() {
                        Ok(_) => game::request(action),
                        Err(error) => self.backup_error = Some(error),
                    }
                }
            }
            ui.same_line();
            if ui.button(localized(lang, "Cancel", "Cancelar")) {
                self.pending_unlock = None;
            }
        });
    }

    fn action_outcome(&self, ui: &Ui, lang: Lang, view: Option<ActionView>) {
        let spawn = view == Some(ActionView::Spawn);
        if let Some(error) = self.backup_error.as_ref().filter(|_| !spawn) {
            let _color = ui.push_style_color(StyleColor::Text, RED);
            ui.text_wrapped(format!("{}: {error}", localized(lang, "Backup failed", "Falha no backup")));
        }
        if let Some(outcome) = game::last_outcome().filter(|outcome|
            !spawn || matches!(outcome.action, Action::SpawnAi { .. } | Action::ClearAiNearby { .. }))
        {
            if outcome.ok {
                ui.text_colored(MOSS, format!("{}: {}", localized(lang, "Done", "Pronto"), outcome.changed));
            } else {
                ui.text_colored(RED, localized(lang, "Failed: see dw-trainer\\trainer.log", "Falhou: veja dw-trainer\\trainer.log"));
            }
        }
    }
}

fn radius_control(ui: &Ui, label: &str, radius: &mut u16) {
    ui.slider_config(label, *RADIUS_M.start() as u16, *RADIUS_M.end() as u16)
        .display_format("%u m").flags(SliderFlags::ALWAYS_CLAMP).build(radius);
}

fn on_entries(toggles: &Toggles) -> impl Iterator<Item = &'static Entry> + '_ {
    ENTRIES.iter().filter(move |entry| entry.get(toggles))
}

#[derive(Clone, Copy)]
struct Rect {
    min: [f32; 2],
    max: [f32; 2],
}

impl Rect {
    fn new(min: [f32; 2], size: [f32; 2]) -> Self {
        Self { min, max: [min[0] + size[0], min[1] + size[1]] }
    }

    fn size(self) -> [f32; 2] {
        [self.max[0] - self.min[0], self.max[1] - self.min[1]]
    }

    fn hovered(self, ui: &Ui) -> bool {
        ui.is_window_hovered() && ui.is_mouse_hovering_rect(self.min, self.max)
    }

    fn fill(self, ui: &Ui, color: [f32; 4], radius: f32) {
        ui.get_window_draw_list().add_rect(self.min, self.max, color).rounding(radius).filled(true).build();
    }

    fn outline(self, ui: &Ui, color: [f32; 4], radius: f32) {
        ui.get_window_draw_list().add_rect(self.min, self.max, color).rounding(radius).build();
    }

    fn label(self, ui: &Ui, label: &str, color: [f32; 4], indent: f32, right: f32) {
        let y = self.min[1] + (self.size()[1] - ui.text_line_height()) / 2.0;
        draw_text(ui, label, [self.min[0] + indent, y], right, color);
    }
}

/// Single-line row text stays within its column at any viewport width.
fn draw_text(ui: &Ui, label: &str, pos: [f32; 2], right: f32, color: [f32; 4]) {
    if right > pos[0] {
        let draw = ui.get_window_draw_list();
        draw.with_clip_rect_intersect(pos, [right, pos[1] + ui.text_line_height()], || {
            draw.add_text(pos, color, label);
        });
    }
}

fn flat_button(ui: &Ui, id: &str, size: [f32; 2]) -> bool {
    let _border = ui.push_style_var(StyleVar::FrameBorderSize(0.0));
    let _bg = ui.push_style_color(StyleColor::Button, [0.0; 4]);
    let _hover = ui.push_style_color(StyleColor::ButtonHovered, [0.0; 4]);
    let _active = ui.push_style_color(StyleColor::ButtonActive, [0.0; 4]);
    ui.button_with_size(id, size)
}

fn pill(ui: &Ui, rect: Rect, label: &str, color: [f32; 4], fill: [f32; 4], border: [f32; 4]) {
    let radius = rect.size()[1] / 2.0;
    rect.fill(ui, fill, radius);
    rect.outline(ui, border, radius);
    let indent = ((rect.size()[0] - ui.calc_text_size(label)[0]) / 2.0).max(3.0);
    rect.label(ui, label, color, indent, rect.max[0] - 2.0);
}

fn draw_tag(ui: &Ui, tag: Tag, lang: Lang, right: f32, y: f32, k: f32) -> f32 {
    let label = tag.label(lang);
    let width = ui.calc_text_size(label)[0] + 12.0 * k;
    let rect = Rect::new([right - width, y], [width, 19.0 * k]);
    let (color, border) = match tag {
        Tag::Save => (AMBER, rgb(0xf0b04a, 0.45)),
        Tag::Testing => (MOSS, rgb(0x8fc0a1, 0.4)),
        Tag::Host => (TEXT_OFF, LINE),
    };
    pill(ui, rect, label, color, [0.0; 4], border);
    if rect.hovered(ui) {
        ui.tooltip_text(tag.help(lang));
    }
    rect.min[0]
}

fn draw_checkbox(ui: &Ui, rect: Rect, on: bool, hovered: bool) {
    let [x, y] = rect.min;
    let k = rect.size()[0] / 18.0;
    if on {
        rect.fill(ui, if hovered { EMBER_HOVER } else { EMBER }, 4.0 * k);
        let draw = ui.get_window_draw_list();
        let mid = [x + 7.5 * k, y + 12.5 * k];
        draw.add_line([x + 4.5 * k, y + 9.5 * k], mid, INK).thickness(2.0 * k).build();
        draw.add_line(mid, [x + 13.5 * k, y + 6.5 * k], INK).thickness(2.0 * k).build();
    } else {
        rect.outline(ui, if hovered { TEXT_OFF } else { BOX_OFF }, 4.0 * k);
    }
}

impl Panel {
    fn header(&self, ui: &Ui, s: &mut settings::Settings, rect: Rect) -> bool {
        let k = self.scale;
        let [x, y] = rect.min;
        rect.fill(ui, TITLE, 0.0);
        ui.get_window_draw_list().add_line([x, rect.max[1]], rect.max, LINE).build();
        let title = "Dragonwilds Trainer";
        let title_end = {
            let _font = self.bold(ui);
            let right = x + 12.0 * k + ui.calc_text_size(title)[0];
            rect.label(ui, title, rgb(0xe9e1d5, 1.0), 12.0 * k, right + 1.0);
            right
        };

        let languages_x = rect.max[0] - 72.0 * k;
        let (status, color, help) = panel_status(s.lang);
        let _font = self.small(ui);
        let status_right = languages_x - 8.0 * k;
        let status_x = (status_right - ui.calc_text_size(&status)[0]).max(title_end + 24.0 * k);
        if status_x < status_right {
            let status_rect = Rect::new([status_x - 12.0 * k, y], [status_right - status_x + 12.0 * k, rect.size()[1]]);
            ui.get_window_draw_list().add_circle([status_x - 8.0 * k, y + rect.size()[1] / 2.0], 3.0 * k, color)
                .filled(true).build();
            status_rect.label(ui, &status, color, 12.0 * k, status_right);
            if status_rect.hovered(ui) {
                if let Some(help) = help {
                    ui.tooltip_text(help);
                } else if status_x + ui.calc_text_size(&status)[0] > status_right {
                    ui.tooltip_text(&status);
                }
            }
        }
        ui.set_cursor_screen_pos([languages_x, y + 5.0 * k]);
        let mut changed = false;
        for (i, (lang, label)) in [(Lang::PtBr, "PT"), (Lang::En, "EN")].into_iter().enumerate() {
            if i > 0 {
                ui.same_line_with_spacing(0.0, 3.0 * k);
            }
            let _bg = ui.push_style_color(StyleColor::Button, if lang == s.lang { BG } else { TITLE });
            let _text = ui.push_style_color(StyleColor::Text, if lang == s.lang { TEXT } else { TEXT_OFF });
            if ui.button_with_size(label, [29.0 * k, 23.0 * k]) && lang != s.lang {
                s.lang = lang;
                changed = true;
            }
        }
        changed
    }

    fn profile_controls(&mut self, ui: &Ui, s: &mut settings::Settings, width: f32) -> bool {
        let k = self.scale;
        let lang = s.lang;
        let left = ui.cursor_screen_pos()[0];
        let mut changed = false;
        let none = localized(lang, "Profile: none", "Perfil: nenhum");
        let selected = self.profile.and_then(|index| s.profiles.get(index))
            .map(|profile| format!("{}: {}", localized(lang, "Profile", "Perfil"), profile.name));
        let mut pick = None;
        let mut delete = false;
        let gap = 4.0 * k;
        let _spacing = ui.push_style_var(StyleVar::ItemSpacing([gap, gap]));
        let save = localized(lang, "Save profile", "Salvar perfil");
        let save_width = ui.calc_text_size(save)[0] + 12.0 * k;
        let delete_width = 24.0 * k;
        ui.set_next_item_width((width - save_width - delete_width - 2.0 * gap).max(1.0));
        if let Some(_combo) = ui.begin_combo("##profile", selected.as_deref().unwrap_or(none)) {
            if ui.selectable_config(none).selected(self.profile.is_none()).build() {
                pick = Some(None);
            }
            for (index, profile) in s.profiles.iter().enumerate() {
                let _id = ui.push_id_usize(index);
                let is_selected = self.profile == Some(index);
                if ui.selectable_config(format!("{}###profile-option", profile.name)).selected(is_selected).build() {
                    pick = Some(Some(index));
                }
                if is_selected {
                    ui.set_item_default_focus();
                }
            }
        }
        ui.same_line();
        {
            let _disabled = ui.begin_disabled(selected.is_none());
            if ui.button_with_size("×##delete-profile", [delete_width, ui.frame_height()]) {
                delete = true;
            }
        }
        if ui.is_item_hovered() {
            ui.tooltip_text(localized(lang, "Delete selected profile", "Excluir perfil selecionado"));
        }
        let was_editing = self.editing_profile;
        if !was_editing {
            ui.same_line();
            if ui.button_with_size(save, [save_width, ui.frame_height()]) {
                self.editing_profile = true;
                self.profile_name.clear();
                self.focus_profile_name = true;
            }
        }

        if delete {
            if let Some(index) = self.profile.take() {
                settings::delete_profile(s, index);
                changed = true;
            }
        } else if let Some(pick) = pick {
            self.profile = pick;
            if let Some(index) = pick {
                settings::apply_profile(s, index);
                changed = true;
            }
        }

        if was_editing {
            if std::mem::take(&mut self.focus_profile_name) {
                ui.set_keyboard_focus_here();
            }
            ui.set_cursor_screen_pos([left, ui.cursor_screen_pos()[1]]);
            let confirm = localized(lang, "Save", "Salvar");
            let cancel = localized(lang, "Cancel", "Cancelar");
            let buttons_width = ui.calc_text_size(confirm)[0] + ui.calc_text_size(cancel)[0] + 16.0 * k;
            ui.set_next_item_width((width - buttons_width - 2.0 * gap).max(1.0));
            let submit = ui.input_text("##profile-name", &mut self.profile_name)
                .hint(localized(lang, "Profile name", "Nome do perfil"))
                .enter_returns_true(true).build();
            ui.same_line();
            let save_clicked = {
                let _disabled = ui.begin_disabled(self.profile_name.trim().is_empty());
                ui.button(confirm)
            };
            let saved = (submit || save_clicked).then(|| settings::save_profile(s, &self.profile_name)).flatten();
            if let Some(index) = saved {
                self.profile = Some(index);
                self.editing_profile = false;
                changed = true;
            }
            ui.same_line();
            if ui.button(cancel) {
                self.editing_profile = false;
            }
        }
        changed
    }

    /// Footer: the profile controls, right-aligned. What is on lives in the On now view.
    fn footer(&mut self, ui: &Ui, s: &mut settings::Settings, layout: &Footer, origin: [f32; 2]) -> bool {
        let k = self.scale;
        let rect = Rect::new(origin, [layout.width, layout.height]);
        rect.fill(ui, TITLE, 0.0);
        ui.get_window_draw_list().add_line(rect.min, [rect.max[0], rect.min[1]], LINE).build();
        let _font = self.small(ui);
        ui.set_cursor_screen_pos([rect.max[0] - layout.profiles_width - 12.0 * k, origin[1] + 8.0 * k]);
        self.profile_controls(ui, s, layout.profiles_width)
    }

    fn panel_window(&mut self, ui: &Ui, s: &mut settings::Settings, flags: WindowFlags, clear_search: bool) -> bool {
        let [w, h] = ui.io().display_size;
        let k = self.scale;
        let width = (720.0 * k).min(w - 24.0 * k).max(1.0);
        let height = (600.0 * k).min(h - 88.0 * k).max(1.0);
        let _pad = ui.push_style_var(StyleVar::WindowPadding([0.0, 0.0]));
        let _spacing = ui.push_style_var(StyleVar::ItemSpacing([0.0, 0.0]));
        let mut changed = false;
        ui.window("##dw-panel")
            .position([w - 16.0 * k, 72.0 * k], Condition::Always)
            .position_pivot([1.0, 0.0])
            .size([width, height], Condition::Always)
            .flags(flags | WindowFlags::NO_TITLE_BAR | WindowFlags::NO_SCROLLBAR | WindowFlags::NO_BRING_TO_FRONT_ON_FOCUS)
            .build(|| {
                let origin = ui.cursor_screen_pos();
                let width = ui.content_region_avail()[0].max(1.0);
                let height = ui.content_region_avail()[1].max(1.0);
                let header_height = 34.0 * k;
                changed |= self.header(ui, s, Rect::new(origin, [width, header_height]));
                let footer = Footer::new(width, k, self.editing_profile);
                let footer_top = (height - footer.height).max(header_height + 1.0);
                let body_height = footer_top - header_height;
                let rail_width = (188.0 * k).min(width * 0.30);
                let divider_x = origin[0] + rail_width;
                ui.get_window_draw_list().add_line(
                    [divider_x, origin[1] + header_height], [divider_x, origin[1] + footer_top], LINE,
                ).build();
                ui.set_cursor_screen_pos([origin[0], origin[1] + header_height]);
                self.rail(ui, s, [rail_width, body_height]);
                ui.same_line_with_spacing(0.0, 1.0 * k);
                {
                    let _pad = ui.push_style_var(StyleVar::WindowPadding([10.0 * k, 8.0 * k]));
                    let _spacing = ui.push_style_var(StyleVar::ItemSpacing([8.0 * k, 6.0 * k]));
                    changed |= self.main_column(ui, s, body_height, clear_search);
                }
                changed |= self.footer(ui, s, &footer, [origin[0], origin[1] + footer_top]);
            });
        changed
    }

    /// Toasts use the render clock even while the panel and icon are closed.
    fn hotkey_toasts(&self, ui: &Ui, w: f32, lang: Lang) {
        if self.toasts.is_empty() {
            return;
        }
        let k = self.scale;
        let _font = self.small(ui);
        ui.window("##dw-hotkeys")
            .position([w - 16.0 * k, 64.0 * k], Condition::Always)
            .position_pivot([1.0, 0.0])
            .flags(WindowFlags::NO_DECORATION | WindowFlags::NO_INPUTS | WindowFlags::NO_MOVE
                | WindowFlags::NO_SAVED_SETTINGS | WindowFlags::NO_FOCUS_ON_APPEARING | WindowFlags::ALWAYS_AUTO_RESIZE)
            .build(|| {
                for &(fired, _) in &self.toasts {
                    if let Some(entry) = catalog::find(fired.id) {
                        let state = if fired.on { localized(lang, "on", "ligado") }
                            else { localized(lang, "off", "desligado") };
                        ui.text_colored(if fired.on { MOSS } else { TEXT_OFF }, format!("{}: {state}", entry.label(lang)));
                    }
                }
            });
    }
}

fn panel_status(lang: Lang) -> (String, [f32; 4], Option<&'static str>) {
    match current() {
        Stage::Ready => {
            let players = game::PLAYERS.load(Ordering::Relaxed);
            if players > 1 {
                let status = match lang {
                    Lang::En => format!("Shared world ({players} players)"),
                    Lang::PtBr => format!("Mundo compartilhado ({players} jogadores)"),
                };
                let help = localized(lang,
                    "Jagex's guidelines allow cheats in single player only.\nUse it only with everyone in the world agreeing.",
                    "As diretrizes da Jagex só permitem cheats no single player.\nUse apenas com quem está no mundo e concorda.");
                (status, AMBER, Some(help))
            } else {
                let status = if game::PLAYER_FOUND.load(Ordering::Relaxed) {
                    localized(lang, "Player found", "Jogador encontrado")
                } else {
                    localized(lang, "Waiting for the world to load", "Aguardando o mundo carregar")
                };
                (status.into(), MOSS, None)
            }
        }
        Stage::Failed => (localized(lang, "Did not load: see dw-trainer\\trainer.log",
            "Não carregou: veja dw-trainer\\trainer.log").into(), RED, None),
        stage => (format!("{}: {}", localized(lang, "Loading", "Carregando"), step_label(stage, lang)), AMBER, None),
    }
}

struct Footer {
    width: f32,
    height: f32,
    profiles_width: f32,
}

impl Footer {
    fn new(width: f32, k: f32, editing: bool) -> Self {
        // The inline editor adds a second line beneath the profile selector.
        let height = if editing { 58.0 * k } else { 38.0 * k };
        Self { width, height, profiles_width: (298.0 * k).min(width - 24.0 * k).max(1.0) }
    }
}

impl Panel {
    fn clear_panel_input(&mut self) {
        self.pending_unlock = None;
        self.capturing = None;
        self.search_active = false;
    }

    /// Top-right card while booting, then briefly "ready" or the failure reason.
    fn boot_card(&self, ui: &Ui, w: f32, lang: Lang) {
        let s = current();
        let t = in_stage();
        let linger = match s {
            Stage::Ready => READY_CARD,
            Stage::Failed => FAILED_CARD,
            _ => Duration::MAX,
        };
        if t > linger {
            return;
        }
        let k = self.scale;
        ui.window("##dw-boot")
            .position([w - 16.0 * k, 16.0 * k], Condition::Always)
            .position_pivot([1.0, 0.0])
            .size([340.0 * k, 0.0], Condition::Always)
            .flags(
                WindowFlags::NO_DECORATION
                    | WindowFlags::NO_INPUTS
                    | WindowFlags::NO_MOVE
                    | WindowFlags::NO_SAVED_SETTINGS
                    | WindowFlags::NO_FOCUS_ON_APPEARING
                    | WindowFlags::NO_NAV,
            )
            .build(|| {
                {
                    let _b = self.bold(ui);
                    ui.text_colored(rgb(0xe9e1d5, 1.0), "Dragonwilds Trainer");
                }
                let secs = boot().elapsed().as_secs();
                let clock = format!("{}:{:02}", secs / 60, secs % 60);
                let right = ui.content_region_avail()[0] + ui.cursor_pos()[0] - ui.calc_text_size(&clock)[0];
                ui.same_line_with_pos(right);
                ui.text_colored(TEXT_OFF, &clock);

                match s {
                    Stage::Ready => {
                        ui.text_colored(MOSS, step_label(s, lang));
                        ui.text_colored(TEXT_OFF, match lang {
                            Lang::PtBr => "Aperte Esc e clique em DW",
                            Lang::En => "Press Esc and click DW",
                        });
                    }
                    Stage::Failed => {
                        ui.text_colored(RED, step_label(s, lang));
                        let why = FAILURE.lock().map(|f| f.clone()).unwrap_or_default();
                        ui.text_wrapped(&why);
                        ui.text_colored(TEXT_OFF, match lang {
                            Lang::PtBr => "Detalhes em dw-trainer\\trainer.log",
                            Lang::En => "Details in dw-trainer\\trainer.log",
                        });
                    }
                    _ => {
                        let n = s as u8 + 1;
                        ui.text_colored(TEXT, format!(
                            "{} · {}",
                            step_label(s, lang),
                            match lang {
                                Lang::PtBr => format!("passo {n} de 4"),
                                Lang::En => format!("step {n} of 4"),
                            }
                        ));
                    }
                }
                let fill = progress(s, t.as_secs_f32());
                let _c = ui.push_style_color(StyleColor::PlotHistogram, if s == Stage::Failed { RED } else { EMBER });
                ProgressBar::new(fill).size([-1.0, 6.0 * k]).overlay_text("").build(ui);
            });
    }
}

impl ImguiRenderLoop for Panel {
    fn initialize<'a>(&'a mut self, ctx: &mut Context, _render_context: &'a mut dyn RenderContext) {
        let [_, h] = ctx.io().display_size;
        let k = (h / 1080.0).clamp(1.0, 2.5);
        self.scale = k;

        // Segoe UI ships with every Windows; the default pixel font is the fallback.
        let font = |file: &str| std::fs::read(format!("C:\\Windows\\Fonts\\{file}")).ok();
        if let (Some(regular), Some(semibold)) = (font("segoeui.ttf"), font("seguisb.ttf")) {
            let cfg = || Some(FontConfig {
                oversample_h: 2,
                glyph_ranges: FontGlyphRanges::from_slice(&[0x20, 0xff, 0x2013, 0x2026, 0]),
                ..FontConfig::default()
            });
            let size = 17.0 * k;
            let atlas = ctx.fonts();
            atlas.add_font(&[FontSource::TtfData { data: &regular, size_pixels: size, config: cfg() }]);
            atlas.add_font(&[FontSource::TtfData { data: &semibold, size_pixels: size, config: cfg() }]);
            atlas.add_font(&[FontSource::TtfData { data: &regular, size_pixels: 14.0 * k, config: cfg() }]);
            self.fonts = Some((0, 1, 2));
        } else {
            ctx.fonts().add_font(&[FontSource::DefaultFontData {
                config: Some(FontConfig { size_pixels: 13.0 * k, ..FontConfig::default() }),
            }]);
        }

        let st = ctx.style_mut();
        st.window_rounding = 10.0;
        st.window_border_size = 1.0;
        st.window_padding = [18.0, 14.0];
        st.window_title_align = [0.0, 0.5];
        st.frame_rounding = 4.0;
        st.frame_padding = [4.0, 3.0];
        st.frame_border_size = 1.0;
        st.item_spacing = [10.0, 9.0];
        st.item_inner_spacing = [10.0, 6.0];
        st.popup_rounding = 6.0;
        st.grab_rounding = 4.0;
        st.scrollbar_size = 8.0;
        st.scale_all_sizes(k);
        let c = &mut st.colors;
        for (slot, color) in [
            (StyleColor::Text, TEXT),
            (StyleColor::TextDisabled, TEXT_OFF),
            (StyleColor::WindowBg, BG),
            (StyleColor::PopupBg, BG),
            (StyleColor::Border, LINE),
            (StyleColor::BorderShadow, [0.0; 4]),
            (StyleColor::FrameBg, TITLE),
            (StyleColor::FrameBgHovered, LINE),
            (StyleColor::FrameBgActive, LINE),
            (StyleColor::TitleBg, TITLE),
            (StyleColor::TitleBgActive, TITLE),
            (StyleColor::TitleBgCollapsed, TITLE),
            (StyleColor::CheckMark, EMBER),
            (StyleColor::Button, ICON_BG),
            (StyleColor::ButtonHovered, LINE),
            (StyleColor::ButtonActive, EMBER),
            (StyleColor::Header, LINE),
            (StyleColor::HeaderHovered, LINE),
            (StyleColor::HeaderActive, EMBER),
            (StyleColor::Separator, LINE),
            (StyleColor::ScrollbarGrab, LINE),
            (StyleColor::PlotHistogram, EMBER),
            (StyleColor::NavHighlight, EMBER),
        ] {
            c[slot as usize] = color;
        }
    }

    fn render(&mut self, ui: &mut Ui) {
        let now = Instant::now();
        let fired = hotkeys::poll(ui.io().want_text_input || self.capturing.is_some());
        self.toasts.retain(|&(_, at)| now.duration_since(at) < Duration::from_millis(1500));
        self.toasts.extend(fired.into_iter().map(|event| (event, now)));
        let clear_search = self.update_visibility();
        let [w, _] = ui.io().display_size;
        let mut s = settings::get();
        let k = self.scale;
        let fixed = WindowFlags::NO_MOVE | WindowFlags::NO_RESIZE | WindowFlags::NO_COLLAPSE | WindowFlags::NO_SAVED_SETTINGS;
        if !self.icon {
            self.clear_panel_input();
            self.boot_card(ui, w, s.lang);
            self.hotkey_toasts(ui, w, s.lang);
            return;
        }
        let mut open = self.open;
        {
            let _b = self.bold(ui);
            let _wp = ui.push_style_var(StyleVar::WindowPadding([0.0, 0.0]));
            let _wb = ui.push_style_var(StyleVar::WindowBorderSize(0.0));
            let _r = ui.push_style_var(StyleVar::FrameRounding(8.0 * k));
            let _bs = ui.push_style_var(StyleVar::FrameBorderSize(1.5 * k));
            let _bc = ui.push_style_color(StyleColor::Border, EMBER);
            let _bg = ui.push_style_color(StyleColor::Button, if open { EMBER } else { ICON_BG });
            let _tx = ui.push_style_color(StyleColor::Text, if open { INK } else { TEXT });
            ui.window("##dw-icon")
                .position([w - 16.0 * k, 16.0 * k], Condition::Always)
                .position_pivot([1.0, 0.0])
                .bg_alpha(0.0)
                .flags(fixed | WindowFlags::NO_DECORATION | WindowFlags::ALWAYS_AUTO_RESIZE)
                .build(|| {
                    if ui.button_with_size("DW", [44.0 * k, 44.0 * k]) {
                        open = !open;
                    }
                    if ui.is_item_hovered() {
                        ui.tooltip_text("Dragonwilds Trainer");
                    }
                });
        }
        self.open = open;
        if self.open {
            let mut changed = false;
            if let Some(id) = self.capturing {
                if let Some(capture) = hotkeys::capture() {
                    self.capturing = None;
                    if let hotkeys::Capture::Key(key) = capture {
                        settings::bind(&mut s, id, key);
                        changed = true;
                    }
                }
            }
            changed |= self.panel_window(ui, &mut s, fixed, clear_search);
            if self.search.trim().is_empty() && self.view == View::OnNow
                && self.capturing.and_then(catalog::find).is_some_and(|entry| !entry.get(&s.toggles))
            {
                self.capturing = None;
            }
            if changed {
                let lang = s.lang;
                settings::set(s);
                self.hotkey_toasts(ui, w, lang);
                return;
            }
        } else {
            self.clear_panel_input();
        }
        self.hotkey_toasts(ui, w, s.lang);
    }
    /// Clicks, typing and keys being bound belong to the panel.
    fn message_filter(&self, io: &Io) -> MessageFilter {
        let mut filter = MessageFilter::empty();
        filter.set(MessageFilter::InputMouse, self.icon && io.want_capture_mouse);
        filter.set(MessageFilter::InputKeyboard, self.open && (io.want_capture_keyboard || self.capturing.is_some()));
        filter
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_views_render_without_a_game() {
        let mut ctx = Context::create();
        ctx.set_ini_filename(None);
        ctx.io_mut().display_size = [1280.0, 720.0];
        ctx.fonts().build_rgba32_texture();
        let mut panel = Panel { scale: 1.0, ..Panel::default() };
        let mut s = settings::Settings::default();

        let views = std::iter::once(View::OnNow)
            .chain(Cat::ALL.into_iter().map(View::Switches))
            .chain(ActionView::ALL.into_iter().map(View::Actions));
        for view in views {
            panel.select_view(view);
            let _ = panel.panel_window(ctx.new_frame(), &mut s, WindowFlags::empty(), false);
            assert!(ctx.render().total_vtx_count > 0);
        }
        panel.select_view(View::Actions(ActionView::Spawn));
        s.zones.push(Zone { name: "Base".into(), center: [0.0; 3], radius_m: 30.0 });
        for lang in [Lang::PtBr, Lang::En] {
            s.lang = lang;
            assert!(!panel.panel_window(ctx.new_frame(), &mut s, WindowFlags::empty(), false));
            assert!(ctx.render().total_vtx_count > 0);
            assert_eq!(s.zones.len(), 1);
        }
        for entry in ENTRIES.iter().take(8) {
            entry.set(&mut s.toggles, true);
        }
        panel.editing_profile = true;
        panel.select_view(View::Actions(ActionView::Unlock));
        panel.pending_unlock = Some(Action::UnlockMounts);
        for (lang, query) in [(Lang::PtBr, ""), (Lang::En, "mounts"), (Lang::PtBr, "voar"), (Lang::En, "zzz")] {
            s.lang = lang;
            panel.search = query.into();
            let _ = panel.panel_window(ctx.new_frame(), &mut s, WindowFlags::empty(), false);
            assert!(ctx.render().total_vtx_count > 0);
        }
    }

    #[test]
    fn bar_only_fills_when_a_step_really_ends() {
        // Every running step stays below the next one, however long it takes.
        for (s, next) in [(Stage::Menu, 0.5), (Stage::Reading, 0.75), (Stage::Hooking, 1.0)] {
            assert!(progress(s, 1.0e6) < next, "{} reached the next step", s as u8);
            assert_eq!(progress(s, 0.0), next - 0.25, "{} starts where the last step ended", s as u8);
        }
        assert_eq!(progress(Stage::Ready, 0.0), 1.0);
        assert!(progress(Stage::Reading, 5.0) < progress(Stage::Reading, 30.0), "moves while waiting");
    }
}
