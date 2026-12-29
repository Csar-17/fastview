//! Barra superior con cápsulas de íconos vectoriales, tooltips y menú contextual.

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Layout, Margin, Order, Pos2,
    Rect, RichText, Sense, Stroke, Ui, pos2, vec2,
};

use super::icons::{self, Icon};
use crate::{
    actions::Action::{self, *},
    config::SortMode,
    editor::{AspectRatio, CropRect, EditTool, QUICK_COLORS, StrokeSize},
};

pub const EDITOR_HEIGHT: f32 = 82.0;

pub struct ToolbarState {
    pub loaded: bool,
    pub multiple: bool,
    pub alpha_grid: bool,
    pub is_fit: bool,
    pub is_actual_size: bool,
    pub editing: bool,
    pub windows_registered: bool,
    pub sort_mode: SortMode,
    pub is_animated: bool,
    pub anim_playing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssocDialogChoice {
    Confirm,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverwriteChoice {
    Overwrite,
    SaveAs,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnsavedChoice {
    Save,
    Discard,
    KeepEditing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrashChoice {
    Confirm,
    Cancel,
}

pub struct EditorBarState {
    pub tool: EditTool,
    pub aspect: AspectRatio,
    pub crop_rect: CropRect,
    pub crop_is_full: bool,
    pub color_index: usize,
    pub stroke_size: StrokeSize,
    pub straighten_dark_bg: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub is_dirty: bool,
    pub image_size: (u32, u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditorCommand {
    SelectTool(EditTool),
    SelectAspect(AspectRatio),
    ApplyCrop,
    RotateLeft,
    RotateRight,
    FlipH,
    FlipV,
    StraightenPreview(f32),
    StraightenCommit(f32),
    ToggleStraightenBg,
    SelectColor(usize),
    SelectStroke(StrokeSize),
    Undo,
    Redo,
    Revert,
    Save,
    SaveAs,
    Done,
}

#[derive(Clone, Copy)]
struct ButtonSpec {
    action: Action,
    icon: Icon,
    label: &'static str,
    shortcut: &'static str,
    tooltip: &'static str,
}

const NAV_ITEMS: &[ButtonSpec] = &[
    ButtonSpec {
        action: Previous,
        icon: Icon::Prev,
        label: "Imagen anterior",
        shortcut: "←",
        tooltip: "Imagen anterior (←)",
    },
    ButtonSpec {
        action: Next,
        icon: Icon::Next,
        label: "Siguiente imagen",
        shortcut: "→",
        tooltip: "Siguiente imagen (→)",
    },
];

const VIEW_ITEMS: &[ButtonSpec] = &[
    ButtonSpec {
        action: Fit,
        icon: Icon::Fit,
        label: "Ajustar",
        shortcut: "0",
        tooltip: "Ajustar a la ventana (0)",
    },
    ButtonSpec {
        action: ActualSize,
        icon: Icon::ActualSize,
        label: "1:1",
        shortcut: "1",
        tooltip: "Tamaño real 1:1 (1)",
    },
    ButtonSpec {
        action: RotateLeft,
        icon: Icon::RotateLeft,
        label: "Rotar izquierda",
        shortcut: "Shift+R",
        tooltip: "Rotar izquierda (Shift+R)",
    },
    ButtonSpec {
        action: RotateRight,
        icon: Icon::RotateRight,
        label: "Rotar derecha",
        shortcut: "R",
        tooltip: "Rotar derecha (R)",
    },
];

const TOOL_ITEMS: &[ButtonSpec] = &[
    ButtonSpec {
        action: Grid,
        icon: Icon::Checkerboard,
        label: "Cuadrícula alfa",
        shortcut: "G",
        tooltip: "Cuadrícula alfa (G)",
    },
    ButtonSpec {
        action: CopyImage,
        icon: Icon::Copy,
        label: "Copiar imagen",
        shortcut: "Ctrl+C",
        tooltip: "Copiar imagen (Ctrl+C)",
    },
    ButtonSpec {
        action: ShowInFolder,
        icon: Icon::RevealFolder,
        label: "Mostrar en carpeta",
        shortcut: "",
        tooltip: "Mostrar en carpeta",
    },
    ButtonSpec {
        action: DeleteToTrash,
        icon: Icon::Trash,
        label: "Mover a la Papelera",
        shortcut: "Supr",
        tooltip: "Mover a la Papelera (Supr)",
    },
];

const OPEN_SPEC: ButtonSpec = ButtonSpec {
    action: Open,
    icon: Icon::OpenFolder,
    label: "Abrir",
    shortcut: "Ctrl+O",
    tooltip: "Abrir archivo (Ctrl+O)",
};

const COPY_PATH_SPEC: ButtonSpec = ButtonSpec {
    action: CopyPath,
    icon: Icon::Copy,
    label: "Copiar ruta",
    shortcut: "Ctrl+Shift+C",
    tooltip: "Copiar ruta (Ctrl+Shift+C)",
};

const FULLSCREEN_SPEC: ButtonSpec = ButtonSpec {
    action: Fullscreen,
    icon: Icon::Fullscreen,
    label: "Pantalla completa",
    shortcut: "F11",
    tooltip: "Pantalla completa (F11)",
};

const HIDE_BAR_SPEC: ButtonSpec = ButtonSpec {
    action: Toolbar,
    icon: Icon::HideBar,
    label: "Ocultar barra",
    shortcut: "T",
    tooltip: "Ocultar barra (T)",
};

fn is_enabled(action: Action, state: &ToolbarState) -> bool {
    match action {
        Open
        | Grid
        | Toolbar
        | Fullscreen
        | ToggleSortMode
        | SetSortMode(_)
        | PromptDefaultViewer
        | OpenWindowsDefaultApps
        | UnregisterWindowsAssoc => true,
        TogglePlayback => state.loaded && state.is_animated && !state.editing,
        Previous | Next => state.multiple && !state.editing,
        _ => state.loaded,
    }
}

fn is_active(action: Action, state: &ToolbarState) -> bool {
    match action {
        Grid => state.alpha_grid,
        Fit => state.loaded && state.is_fit,
        ActualSize => state.loaded && state.is_actual_size,
        Edit => state.loaded && state.editing,
        ToggleSortMode => state.sort_mode == SortMode::ModifiedDesc,
        TogglePlayback => state.loaded && state.is_animated && state.anim_playing,
        _ => false,
    }
}

pub fn show(ui: &mut Ui, state: &ToolbarState) -> Option<Action> {
    let mut clicked = None;
    let panel_response = egui::Panel::top("toolbar")
        .exact_size(46.0)
        .resizable(false)
        .frame(
            egui::Frame::NONE
                .fill(Color32::from_rgb(24, 27, 33))
                .inner_margin(Margin::symmetric(10, 0)),
        )
        .show(ui, |ui| {
            let width = ui.available_width();
            let show_view = width >= 620.0;
            let show_tools = width >= 820.0;

            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;

                if open_button(ui) {
                    clicked = Some(Open);
                }

                capsule(ui, |ui| {
                    for spec in NAV_ITEMS {
                        if tool_icon_button(ui, spec, state) {
                            clicked = Some(spec.action);
                        }
                    }
                    thin_divider(ui);
                    if sort_toggle_button(ui, state) {
                        clicked = Some(ToggleSortMode);
                    }
                });

                if show_view {
                    capsule(ui, |ui| {
                        for (idx, spec) in VIEW_ITEMS.iter().enumerate() {
                            if idx == 2 {
                                thin_divider(ui);
                            }
                            if tool_icon_button(ui, spec, state) {
                                clicked = Some(spec.action);
                            }
                        }
                    });
                }

                if show_tools {
                    capsule(ui, |ui| {
                        for (idx, spec) in TOOL_ITEMS.iter().enumerate() {
                            if idx == 1 || idx == 3 {
                                thin_divider(ui);
                            }
                            if tool_icon_button(ui, spec, state) {
                                clicked = Some(spec.action);
                            }
                        }
                    });
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    capsule(ui, |ui| {
                        if tool_icon_button(ui, &HIDE_BAR_SPEC, state) {
                            clicked = Some(Toolbar);
                        }
                        if tool_icon_button(ui, &FULLSCREEN_SPEC, state) {
                            clicked = Some(Fullscreen);
                        }
                        if let Some(action) = more_menu(ui, state, !show_view, !show_tools) {
                            clicked = Some(action);
                        }
                    });
                    if edit_button(ui, state) {
                        clicked = Some(Edit);
                    }
                });
            });
        });
    let panel_rect = panel_response.response.rect;
    ui.painter().hline(
        panel_rect.x_range(),
        panel_rect.bottom(),
        Stroke::new(1.0, Color32::from_rgb(40, 45, 54)),
    );
    clicked
}

fn capsule(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE
        .fill(Color32::from_rgb(33, 37, 44))
        .stroke(Stroke::new(1.0, Color32::from_rgb(47, 53, 63)))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(4, 3))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            add_contents(ui);
        });
}

fn thin_divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(5.0, 18.0), Sense::hover());
    let x = rect.center().x;
    ui.painter().line_segment(
        [pos2(x, rect.top() + 2.0), pos2(x, rect.bottom() - 2.0)],
        Stroke::new(1.0, Color32::from_rgb(56, 62, 74)),
    );
}

fn open_button(ui: &mut Ui) -> bool {
    let desired = vec2(74.0, 28.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    let bg = if response.is_pointer_button_down_on() {
        Color32::from_rgb(90, 198, 186)
    } else if response.hovered() {
        Color32::from_rgb(132, 232, 220)
    } else {
        super::ACCENT
    };
    let fg = Color32::from_rgb(9, 28, 31);
    ui.painter().rect_filled(rect, 7, bg);
    let icon_rect =
        Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), vec2(15.0, 15.0));
    icons::paint(OPEN_SPEC.icon, ui.painter(), icon_rect, fg);
    ui.painter().text(
        pos2(rect.left() + 29.0, rect.center().y),
        Align2::LEFT_CENTER,
        OPEN_SPEC.label,
        FontId::proportional(13.0),
        fg,
    );
    let clicked = response.clicked();
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(OPEN_SPEC.tooltip);
    clicked
}

fn edit_button(ui: &mut Ui, state: &ToolbarState) -> bool {
    let enabled = state.loaded;
    let active = enabled && state.editing;
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(78.0, 32.0), sense);
    let hovered = enabled && response.hovered();
    let (fill, stroke, fg) = if !enabled {
        (
            Color32::from_rgb(30, 34, 41),
            Stroke::new(1.0, Color32::from_rgb(42, 47, 56)),
            Color32::from_gray(92),
        )
    } else if active {
        (
            Color32::from_rgb(24, 72, 74),
            Stroke::new(1.0, super::ACCENT),
            super::ACCENT,
        )
    } else if response.is_pointer_button_down_on() {
        (
            Color32::from_rgb(56, 63, 75),
            Stroke::new(1.0, Color32::from_rgb(70, 78, 92)),
            Color32::WHITE,
        )
    } else if hovered {
        (
            Color32::from_rgb(47, 53, 63),
            Stroke::new(1.0, Color32::from_rgb(70, 78, 92)),
            Color32::from_rgb(238, 242, 248),
        )
    } else {
        (
            Color32::from_rgb(33, 37, 44),
            Stroke::new(1.0, Color32::from_rgb(47, 53, 63)),
            Color32::from_rgb(212, 220, 232),
        )
    };
    ui.painter()
        .rect(rect, 8, fill, stroke, egui::StrokeKind::Inside);
    let icon_rect =
        Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), vec2(14.0, 14.0));
    icons::paint(Icon::Edit, ui.painter(), icon_rect, fg);
    ui.painter().text(
        pos2(rect.left() + 29.0, rect.center().y),
        Align2::LEFT_CENTER,
        "Editar",
        FontId::proportional(13.0),
        fg,
    );
    let clicked = enabled && response.clicked();
    let response = if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    };
    response.on_hover_text(if active {
        "Salir de edición (Esc)"
    } else {
        "Editar imagen (E)"
    });
    clicked
}

fn tool_icon_button(ui: &mut Ui, spec: &ButtonSpec, state: &ToolbarState) -> bool {
    let enabled = is_enabled(spec.action, state);
    let active = is_active(spec.action, state);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let size = if spec.action == ActualSize {
        vec2(32.0, 26.0)
    } else {
        vec2(28.0, 26.0)
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let hovered = enabled && response.hovered();

    if active {
        ui.painter().rect(
            rect,
            6,
            Color32::from_rgb(24, 72, 74),
            Stroke::new(1.0, super::ACCENT),
            egui::StrokeKind::Inside,
        );
    } else if hovered {
        let fill = if response.is_pointer_button_down_on() {
            Color32::from_rgb(56, 63, 75)
        } else {
            Color32::from_rgb(47, 53, 63)
        };
        ui.painter().rect_filled(rect, 6, fill);
    }

    let color = if !enabled {
        Color32::from_gray(92)
    } else if active {
        super::ACCENT
    } else if hovered {
        Color32::from_rgb(238, 242, 248)
    } else {
        Color32::from_rgb(198, 206, 218)
    };

    if spec.action == ActualSize {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            "1:1",
            FontId::proportional(11.5),
            color,
        );
    } else {
        let icon_rect = Rect::from_center_size(rect.center(), vec2(15.0, 15.0));
        icons::paint(spec.icon, ui.painter(), icon_rect, color);
    }

    let clicked = enabled && response.clicked();
    let response = if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    };
    response.on_hover_text(spec.tooltip);
    clicked
}

fn sort_toggle_button(ui: &mut Ui, state: &ToolbarState) -> bool {
    let by_date = state.sort_mode == SortMode::ModifiedDesc;
    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 26.0), Sense::click());
    let hovered = response.hovered();
    if by_date {
        ui.painter().rect(
            rect,
            6,
            Color32::from_rgb(24, 72, 74),
            Stroke::new(1.0, super::ACCENT),
            egui::StrokeKind::Inside,
        );
    } else if hovered {
        let fill = if response.is_pointer_button_down_on() {
            Color32::from_rgb(56, 63, 75)
        } else {
            Color32::from_rgb(47, 53, 63)
        };
        ui.painter().rect_filled(rect, 6, fill);
    }
    let color = if by_date {
        super::ACCENT
    } else if hovered {
        Color32::from_rgb(238, 242, 248)
    } else {
        Color32::from_rgb(198, 206, 218)
    };
    let icon = if by_date {
        Icon::SortDate
    } else {
        Icon::SortName
    };
    icons::paint(
        icon,
        ui.painter(),
        Rect::from_center_size(rect.center(), vec2(15.0, 15.0)),
        color,
    );
    let clicked = response.clicked();
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(if by_date {
            "Orden: Fecha (más recientes) · Clic para ordenar por nombre"
        } else {
            "Orden: Nombre (natural) · Clic para ordenar por fecha"
        });
    clicked
}

fn more_menu(
    ui: &mut Ui,
    state: &ToolbarState,
    include_view: bool,
    include_tools: bool,
) -> Option<Action> {
    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 26.0), Sense::click());
    let popup_open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    if popup_open || response.hovered() {
        ui.painter()
            .rect_filled(rect, 6, Color32::from_rgb(47, 53, 63));
    }
    let color = if popup_open || response.hovered() {
        Color32::from_rgb(238, 242, 248)
    } else {
        Color32::from_rgb(198, 206, 218)
    };
    icons::paint(
        Icon::More,
        ui.painter(),
        Rect::from_center_size(rect.center(), vec2(15.0, 15.0)),
        color,
    );
    let mut clicked = None;
    egui::Popup::menu(&response).show(|ui| {
        ui.set_min_width(if cfg!(windows) { 305.0 } else { 215.0 });
        if include_view {
            for spec in VIEW_ITEMS {
                if menu_row(
                    ui,
                    spec.icon,
                    spec.label,
                    spec.shortcut,
                    is_enabled(spec.action, state),
                    is_active(spec.action, state),
                ) {
                    clicked = Some(spec.action);
                    ui.close();
                }
            }
            ui.separator();
        }
        if include_tools {
            for spec in TOOL_ITEMS {
                if menu_row(
                    ui,
                    spec.icon,
                    spec.label,
                    spec.shortcut,
                    is_enabled(spec.action, state),
                    is_active(spec.action, state),
                ) {
                    clicked = Some(spec.action);
                    ui.close();
                }
            }
            ui.separator();
        }
        if menu_row(
            ui,
            COPY_PATH_SPEC.icon,
            COPY_PATH_SPEC.label,
            COPY_PATH_SPEC.shortcut,
            is_enabled(COPY_PATH_SPEC.action, state),
            false,
        ) {
            clicked = Some(COPY_PATH_SPEC.action);
            ui.close();
        }
        if state.loaded && state.is_animated && !state.editing {
            let (pb_icon, pb_label) = if state.anim_playing {
                (Icon::Pause, "Pausar animación")
            } else {
                (Icon::Play, "Reproducir animación")
            };
            if menu_row(ui, pb_icon, pb_label, "P", true, state.anim_playing) {
                clicked = Some(TogglePlayback);
                ui.close();
            }
        }
        ui.separator();
        if menu_row(
            ui,
            Icon::SortName,
            "Ordenar por nombre",
            "",
            true,
            state.sort_mode == SortMode::Name,
        ) {
            clicked = Some(SetSortMode(SortMode::Name));
            ui.close();
        }
        if menu_row(
            ui,
            Icon::SortDate,
            "Ordenar por fecha (recientes)",
            "",
            true,
            state.sort_mode == SortMode::ModifiedDesc,
        ) {
            clicked = Some(SetSortMode(SortMode::ModifiedDesc));
            ui.close();
        }
        #[cfg(windows)]
        {
            ui.separator();
            if menu_row(
                ui,
                Icon::DefaultApp,
                "Establecer como visor predeterminado...",
                "",
                true,
                false,
            ) {
                clicked = Some(PromptDefaultViewer);
                ui.close();
            }
            if state.windows_registered {
                if menu_row(
                    ui,
                    Icon::ExternalApps,
                    "Abrir Configuración de apps",
                    "",
                    true,
                    false,
                ) {
                    clicked = Some(OpenWindowsDefaultApps);
                    ui.close();
                }
                if menu_row(
                    ui,
                    Icon::RemoveAssoc,
                    "Quitar registro de Windows",
                    "",
                    true,
                    false,
                ) {
                    clicked = Some(UnregisterWindowsAssoc);
                    ui.close();
                }
            }
        }
    });
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Más acciones");
    clicked
}

pub fn menu_row(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    shortcut: &str,
    enabled: bool,
    active: bool,
) -> bool {
    let width = ui.available_width().max(210.0);
    let (rect, response) = ui.allocate_exact_size(
        vec2(width, 26.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let hovered = enabled && response.hovered();
    if active && enabled {
        ui.painter()
            .rect_filled(rect, 5, Color32::from_rgb(24, 72, 74));
    } else if hovered {
        ui.painter()
            .rect_filled(rect, 5, Color32::from_rgb(47, 53, 63));
    }

    let fg = if !enabled {
        Color32::from_gray(96)
    } else if active {
        super::ACCENT
    } else if hovered {
        Color32::WHITE
    } else {
        Color32::from_rgb(220, 226, 234)
    };

    let icon_rect =
        Rect::from_center_size(pos2(rect.left() + 14.0, rect.center().y), vec2(14.0, 14.0));
    icons::paint(icon, ui.painter(), icon_rect, fg);

    ui.painter().text(
        pos2(rect.left() + 28.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        fg,
    );

    if !shortcut.is_empty() {
        let key_color = if !enabled {
            Color32::from_gray(82)
        } else if active {
            super::ACCENT
        } else {
            Color32::from_gray(145)
        };
        ui.painter().text(
            pos2(rect.right() - 8.0, rect.center().y),
            Align2::RIGHT_CENTER,
            shortcut,
            FontId::proportional(11.5),
            key_color,
        );
    }

    let clicked = enabled && response.clicked();
    if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand);
    }
    clicked
}

pub fn context_menu(ui: &mut Ui, state: &ToolbarState, toolbar_visible: bool) -> Option<Action> {
    ui.set_min_width(235.0);
    let (bar_icon, bar_label) = if toolbar_visible {
        (Icon::HideBar, "Ocultar barra")
    } else {
        (Icon::ShowBar, "Mostrar barra")
    };
    let edit_label = if state.editing {
        "Salir de edición"
    } else {
        "Editar"
    };
    let entries: &[Option<(Action, Icon, &str, &str)>] = &[
        Some((Toolbar, bar_icon, bar_label, "T")),
        Some((Edit, Icon::Edit, edit_label, "E")),
        None,
        Some((Fit, Icon::Fit, "Ajustar", "0")),
        Some((ActualSize, Icon::ActualSize, "1:1", "1")),
        Some((RotateLeft, Icon::RotateLeft, "Rotar izquierda", "Shift+R")),
        Some((RotateRight, Icon::RotateRight, "Rotar derecha", "R")),
        None,
        Some((Grid, Icon::Checkerboard, "Cuadrícula alfa", "G")),
        None,
        Some((
            SetSortMode(SortMode::Name),
            Icon::SortName,
            "Ordenar por nombre",
            "",
        )),
        Some((
            SetSortMode(SortMode::ModifiedDesc),
            Icon::SortDate,
            "Ordenar por fecha (recientes)",
            "",
        )),
        None,
        Some((Open, Icon::OpenFolder, "Abrir archivo", "Ctrl+O")),
        Some((ShowInFolder, Icon::RevealFolder, "Mostrar en carpeta", "")),
        Some((DeleteToTrash, Icon::Trash, "Mover a la Papelera", "Supr")),
    ];
    let mut clicked = None;
    if state.loaded && state.is_animated && !state.editing {
        let (pb_icon, pb_label) = if state.anim_playing {
            (Icon::Pause, "Pausar animación")
        } else {
            (Icon::Play, "Reproducir animación")
        };
        if menu_row(ui, pb_icon, pb_label, "P", true, state.anim_playing) {
            clicked = Some(TogglePlayback);
            ui.close();
        }
        ui.separator();
    }
    for entry in entries {
        let Some(&(action, icon, label, key)) = entry.as_ref() else {
            ui.separator();
            continue;
        };
        if menu_row(
            ui,
            icon,
            label,
            key,
            is_enabled(action, state),
            is_active(action, state),
        ) {
            clicked = Some(action);
            ui.close();
        }
    }
    clicked
}

pub fn peek_button(ctx: &egui::Context, top_y: f32) -> (Rect, bool) {
    let mut clicked = false;
    let area = egui::Area::new(egui::Id::unique("toolbar_peek"))
        .anchor(Align2::CENTER_TOP, vec2(0.0, top_y + 6.0))
        .order(Order::Foreground)
        .movable(false)
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(Color32::from_rgba_unmultiplied(26, 29, 35, 240))
                .stroke(Stroke::new(1.0, Color32::from_gray(72)))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(138.0, 24.0), Sense::click());
                    let fg = if response.hovered() {
                        super::ACCENT
                    } else {
                        Color32::from_rgb(220, 226, 234)
                    };
                    icons::paint(
                        Icon::ShowBar,
                        ui.painter(),
                        Rect::from_center_size(
                            pos2(rect.left() + 12.0, rect.center().y),
                            vec2(14.0, 14.0),
                        ),
                        fg,
                    );
                    ui.painter().text(
                        pos2(rect.left() + 26.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        "Mostrar barra (T)",
                        FontId::proportional(12.5),
                        fg,
                    );
                    clicked = response.clicked();
                    response.on_hover_cursor(CursorIcon::PointingHand);
                });
        });
    (area.response.rect, clicked)
}

pub fn floating_nav_arrow(ctx: &egui::Context, id: &'static str, pos: Pos2, icon: Icon) -> bool {
    let mut clicked = false;
    egui::Area::new(egui::Id::unique(id))
        .fixed_pos(pos)
        .order(Order::Foreground)
        .movable(false)
        .show(ctx, |ui| {
            let size = vec2(40.0, 40.0);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            let hovered = response.hovered();
            let fill = if response.is_pointer_button_down_on() {
                Color32::from_rgba_unmultiplied(38, 44, 54, 225)
            } else if hovered {
                Color32::from_rgba_unmultiplied(32, 37, 45, 215)
            } else {
                Color32::from_rgba_unmultiplied(22, 26, 32, 175)
            };
            let stroke_color = if hovered {
                super::ACCENT
            } else {
                Color32::from_rgba_unmultiplied(120, 130, 146, 120)
            };
            let icon_color = if hovered {
                super::ACCENT
            } else {
                Color32::from_rgb(232, 236, 242)
            };
            ui.painter()
                .circle(rect.center(), 19.0, fill, Stroke::new(1.0, stroke_color));
            icons::paint(
                icon,
                ui.painter(),
                Rect::from_center_size(rect.center(), vec2(18.0, 18.0)),
                icon_color,
            );
            clicked = response.clicked();
            response.on_hover_cursor(CursorIcon::PointingHand);
        });
    clicked
}

pub fn assoc_modal(
    ctx: &egui::Context,
    exe_path: &str,
    in_target_dir: bool,
) -> Option<AssocDialogChoice> {
    let mut choice = None;
    let modal = egui::Modal::new(egui::Id::unique("windows_assoc_modal"))
        .backdrop_color(Color32::from_black_alpha(170))
        .frame(modal_frame())
        .show(ctx, |ui| {
            ui.set_width(430.0);
            ui.spacing_mut().item_spacing.y = 10.0;

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (icon_rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                icons::paint(Icon::DefaultApp, ui.painter(), icon_rect, super::ACCENT);
                ui.label(
                    RichText::new("Establecer como visor predeterminado")
                        .size(15.5)
                        .strong()
                        .color(Color32::from_rgb(238, 242, 248)),
                );
            });

            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Registra fastview en tu usuario actual (HKCU) para los formatos PNG, JPEG, GIF, WebP y BMP y abre Configuración de Windows para seleccionarlo.\nNo requiere administrador y es 100 % reversible desde el menú Más o con --unregister.",
                    )
                    .size(13.0)
                    .color(Color32::from_rgb(198, 206, 218)),
                )
                .wrap(),
            );

            egui::Frame::NONE
                .fill(Color32::from_rgb(20, 23, 28))
                .stroke(Stroke::new(1.0, Color32::from_rgb(42, 47, 56)))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("Ejecutable: {exe_path}"))
                                .size(11.5)
                                .color(Color32::from_rgb(162, 171, 184)),
                        )
                        .wrap(),
                    );
                });

            if in_target_dir {
                egui::Frame::NONE
                    .fill(Color32::from_rgb(48, 38, 20))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(166, 124, 46)))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.label(
                            RichText::new("Ejecutable en carpeta temporal (\\target\\)")
                                .size(12.5)
                                .strong()
                                .color(Color32::from_rgb(245, 198, 102)),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Se recomienda copiar fastview.exe a una carpeta fija (por ejemplo C:\\Apps\\fastview\\ o E:\\Apps\\fastview\\) antes de asociarlo, para no romper los accesos al limpiar o recompilar. Puedes continuar si deseas registrar esta ruta actual.",
                                )
                                .size(12.0)
                                .color(Color32::from_rgb(232, 224, 208)),
                            )
                            .wrap(),
                        );
                    });
            }

            ui.add_space(2.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if dialog_button(ui, "Registrar y abrir Configuración", true) {
                    choice = Some(AssocDialogChoice::Confirm);
                }
                if dialog_button(ui, "Cancelar", false) {
                    choice = Some(AssocDialogChoice::Cancel);
                }
            });
        });

    if choice.is_none() && modal.should_close() {
        return Some(AssocDialogChoice::Cancel);
    }
    choice
}

pub fn overwrite_modal(ctx: &egui::Context, file_name: &str) -> Option<OverwriteChoice> {
    let mut choice = None;
    let modal = egui::Modal::new(egui::Id::unique("overwrite_save_modal"))
        .backdrop_color(Color32::from_black_alpha(170))
        .frame(modal_frame())
        .show(ctx, |ui| {
            ui.set_width(390.0);
            ui.spacing_mut().item_spacing.y = 10.0;

            ui.label(
                RichText::new("¿Sobrescribir el archivo original?")
                    .size(15.5)
                    .strong()
                    .color(Color32::from_rgb(238, 242, 248)),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "Se reemplazará \"{file_name}\" mediante escritura atómica. Si prefieres conservar el original, elige Guardar como..."
                    ))
                    .size(13.0)
                    .color(Color32::from_rgb(198, 206, 218)),
                )
                .wrap(),
            );
            ui.add_space(2.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if dialog_button(ui, "Sobrescribir", true) {
                    choice = Some(OverwriteChoice::Overwrite);
                }
                if dialog_button(ui, "Guardar como...", false) {
                    choice = Some(OverwriteChoice::SaveAs);
                }
                if dialog_button(ui, "Cancelar", false) {
                    choice = Some(OverwriteChoice::Cancel);
                }
            });
        });

    if choice.is_none() && modal.should_close() {
        return Some(OverwriteChoice::Cancel);
    }
    choice
}

pub fn unsaved_modal(ctx: &egui::Context, file_name: &str) -> Option<UnsavedChoice> {
    let mut choice = None;
    let modal = egui::Modal::new(egui::Id::unique("unsaved_changes_modal"))
        .backdrop_color(Color32::from_black_alpha(170))
        .frame(modal_frame())
        .show(ctx, |ui| {
            ui.set_width(390.0);
            ui.spacing_mut().item_spacing.y = 10.0;

            ui.label(
                RichText::new("Hay cambios sin guardar")
                    .size(15.5)
                    .strong()
                    .color(Color32::from_rgb(238, 242, 248)),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "Tienes ediciones pendientes en \"{file_name}\". ¿Deseas guardarlas antes de continuar?"
                    ))
                    .size(13.0)
                    .color(Color32::from_rgb(198, 206, 218)),
                )
                .wrap(),
            );
            ui.add_space(2.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if dialog_button(ui, "Guardar", true) {
                    choice = Some(UnsavedChoice::Save);
                }
                if dialog_button(ui, "Descartar", false) {
                    choice = Some(UnsavedChoice::Discard);
                }
                if dialog_button(ui, "Seguir editando", false) {
                    choice = Some(UnsavedChoice::KeepEditing);
                }
            });
        });

    if choice.is_none() && modal.should_close() {
        return Some(UnsavedChoice::KeepEditing);
    }
    choice
}

pub fn trash_modal(
    ctx: &egui::Context,
    file_name: &str,
    has_unsaved_edits: bool,
) -> Option<TrashChoice> {
    let mut choice = None;
    let warn_accent = Color32::from_rgb(235, 134, 108);
    let modal = egui::Modal::new(egui::Id::unique("move_to_trash_modal"))
        .backdrop_color(Color32::from_black_alpha(170))
        .frame(modal_frame())
        .show(ctx, |ui| {
            ui.set_width(395.0);
            ui.spacing_mut().item_spacing.y = 10.0;

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (icon_rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                icons::paint(Icon::Trash, ui.painter(), icon_rect, warn_accent);
                ui.label(
                    RichText::new("Mover a la Papelera")
                        .size(15.5)
                        .strong()
                        .color(Color32::from_rgb(238, 242, 248)),
                );
            });

            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "¿Mover \"{file_name}\" a la Papelera de reciclaje de Windows? Podrás recuperarlo desde la Papelera."
                    ))
                    .size(13.0)
                    .color(Color32::from_rgb(198, 206, 218)),
                )
                .wrap(),
            );

            if has_unsaved_edits {
                egui::Frame::NONE
                    .fill(Color32::from_rgb(48, 38, 20))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(166, 124, 46)))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Tienes cambios sin guardar en el modo edición; al enviarlo a la Papelera se descartarán.",
                                )
                                .size(12.0)
                                .color(Color32::from_rgb(245, 206, 120)),
                            )
                            .wrap(),
                        );
                    });
            }

            ui.add_space(2.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if dialog_button_styled(ui, "Mover a la Papelera", DialogButtonStyle::Warning) {
                    choice = Some(TrashChoice::Confirm);
                }
                if dialog_button(ui, "Cancelar", false) {
                    choice = Some(TrashChoice::Cancel);
                }
            });
        });

    if choice.is_none() {
        if modal.should_close() {
            return Some(TrashChoice::Cancel);
        }
        if modal.is_top_modal
            && !modal.any_popup_open
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
        {
            return Some(TrashChoice::Confirm);
        }
    }
    choice
}

fn modal_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(Color32::from_rgb(26, 29, 35))
        .stroke(Stroke::new(1.0, Color32::from_rgb(56, 62, 74)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(18))
}

pub fn editor_panel(
    ui: &mut Ui,
    state: &EditorBarState,
    straighten_deg: &mut f32,
) -> Option<EditorCommand> {
    let mut cmd = None;
    let panel = egui::Frame::NONE
        .fill(Color32::from_rgb(22, 25, 31))
        .inner_margin(Margin::symmetric(12, 6))
        .show(ui, |ui| {
            ui.set_height(EDITOR_HEIGHT - 12.0);
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);

            // Fila 1: herramientas principales + historial y guardado.
            egui::ScrollArea::horizontal()
                .id_salt("editor_row_1")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        capsule(ui, |ui| {
                            for (tool, icon, label) in [
                                (EditTool::Crop, Icon::Crop, "Recortar"),
                                (EditTool::Transform, Icon::Transform, "Transformar"),
                                (EditTool::Rect, Icon::RectTool, "Rectángulo"),
                                (EditTool::Arrow, Icon::ArrowTool, "Flecha"),
                                (EditTool::Pixelate, Icon::Pixelate, "Pixelar"),
                            ] {
                                if editor_pill_button(
                                    ui,
                                    Some(icon),
                                    label,
                                    true,
                                    state.tool == tool,
                                    false,
                                    "",
                                ) {
                                    cmd = Some(EditorCommand::SelectTool(tool));
                                }
                            }
                        });

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if editor_pill_button(
                                ui,
                                Some(Icon::Check),
                                "Listo",
                                true,
                                false,
                                true,
                                "Cerrar edición (Esc)",
                            ) {
                                cmd = Some(EditorCommand::Done);
                            }
                            if editor_pill_button(
                                ui,
                                Some(Icon::SaveAs),
                                "Guardar como...",
                                true,
                                false,
                                false,
                                "Guardar como... (Ctrl+Shift+S)",
                            ) {
                                cmd = Some(EditorCommand::SaveAs);
                            }
                            if editor_pill_button(
                                ui,
                                Some(Icon::Save),
                                "Guardar",
                                state.is_dirty,
                                false,
                                false,
                                "Guardar sobrescribiendo (Ctrl+S)",
                            ) {
                                cmd = Some(EditorCommand::Save);
                            }

                            capsule(ui, |ui| {
                                if editor_icon_button(
                                    ui,
                                    Icon::Revert,
                                    state.is_dirty,
                                    "Revertir todos los cambios",
                                ) {
                                    cmd = Some(EditorCommand::Revert);
                                }
                                if editor_icon_button(
                                    ui,
                                    Icon::Redo,
                                    state.can_redo,
                                    "Rehacer (Ctrl+Y / Ctrl+Shift+Z)",
                                ) {
                                    cmd = Some(EditorCommand::Redo);
                                }
                                if editor_icon_button(
                                    ui,
                                    Icon::Undo,
                                    state.can_undo,
                                    "Deshacer (Ctrl+Z)",
                                ) {
                                    cmd = Some(EditorCommand::Undo);
                                }
                            });
                        });
                    });
                });

            // Fila 2: opciones de la herramienta activa.
            egui::ScrollArea::horizontal()
                .id_salt("editor_row_2")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        match state.tool {
                            EditTool::Crop => {
                                capsule(ui, |ui| {
                                    for &aspect in AspectRatio::PRIMARY {
                                        if editor_pill_button(
                                            ui,
                                            None,
                                            aspect.label(),
                                            true,
                                            state.aspect == aspect,
                                            false,
                                            "",
                                        ) {
                                            cmd = Some(EditorCommand::SelectAspect(aspect));
                                        }
                                    }
                                    if let Some(aspect) = aspect_more_menu(ui, state.aspect) {
                                        cmd = Some(EditorCommand::SelectAspect(aspect));
                                    }
                                });

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if editor_pill_button(
                                        ui,
                                        Some(Icon::Check),
                                        "Aplicar recorte",
                                        !state.crop_is_full,
                                        false,
                                        !state.crop_is_full,
                                        "Aplicar el recorte actual",
                                    ) {
                                        cmd = Some(EditorCommand::ApplyCrop);
                                    }
                                    ui.label(
                                        RichText::new(format!(
                                            "{} × {} px",
                                            state.crop_rect.width, state.crop_rect.height
                                        ))
                                        .size(12.0)
                                        .color(Color32::from_rgb(176, 185, 198)),
                                    );
                                });
                            }
                            EditTool::Transform => {
                                capsule(ui, |ui| {
                                    if editor_icon_button(
                                        ui,
                                        Icon::RotateLeft,
                                        true,
                                        "Rotar 90° a la izquierda (Shift+R)",
                                    ) {
                                        cmd = Some(EditorCommand::RotateLeft);
                                    }
                                    if editor_icon_button(
                                        ui,
                                        Icon::RotateRight,
                                        true,
                                        "Rotar 90° a la derecha (R)",
                                    ) {
                                        cmd = Some(EditorCommand::RotateRight);
                                    }
                                    thin_divider(ui);
                                    if editor_icon_button(
                                        ui,
                                        Icon::FlipH,
                                        true,
                                        "Voltear horizontalmente",
                                    ) {
                                        cmd = Some(EditorCommand::FlipH);
                                    }
                                    if editor_icon_button(
                                        ui,
                                        Icon::FlipV,
                                        true,
                                        "Voltear verticalmente",
                                    ) {
                                        cmd = Some(EditorCommand::FlipV);
                                    }
                                });

                                capsule(ui, |ui| {
                                    let (icon_rect, _) =
                                        ui.allocate_exact_size(vec2(18.0, 22.0), Sense::hover());
                                    icons::paint(
                                        Icon::Straighten,
                                        ui.painter(),
                                        Rect::from_center_size(icon_rect.center(), vec2(14.0, 14.0)),
                                        Color32::from_rgb(198, 206, 218),
                                    );
                                    ui.label(
                                        RichText::new("Enderezar")
                                            .size(12.0)
                                            .color(Color32::from_rgb(206, 214, 224)),
                                    );
                                    let slider = ui.add(
                                        egui::Slider::new(straighten_deg, -45.0..=45.0)
                                            .step_by(0.5)
                                            .show_value(false),
                                    );
                                    if slider.dragged() {
                                        cmd = Some(EditorCommand::StraightenPreview(*straighten_deg));
                                    } else if slider.drag_stopped() || slider.changed() {
                                        cmd = Some(EditorCommand::StraightenCommit(*straighten_deg));
                                    }
                                    ui.label(
                                        RichText::new(format!("{straighten_deg:+.1}°"))
                                            .size(12.0)
                                            .color(super::ACCENT),
                                    );
                                    if editor_pill_button(
                                        ui,
                                        None,
                                        "0°",
                                        straighten_deg.abs() >= 0.05,
                                        false,
                                        false,
                                        "Restablecer ángulo a 0°",
                                    ) {
                                        *straighten_deg = 0.0;
                                        cmd = Some(EditorCommand::StraightenCommit(0.0));
                                    }
                                });

                                let bg_label = if state.straighten_dark_bg {
                                    "Fondo: Oscuro"
                                } else {
                                    "Fondo: Transp."
                                };
                                if editor_pill_button(
                                    ui,
                                    None,
                                    bg_label,
                                    true,
                                    !state.straighten_dark_bg,
                                    false,
                                    "Alternar fondo al enderezar (transparente para PNG/WebP, oscuro para JPG/BMP)",
                                ) {
                                    cmd = Some(EditorCommand::ToggleStraightenBg);
                                }
                            }
                            EditTool::Rect | EditTool::Arrow | EditTool::Pixelate => {
                                if state.tool != EditTool::Pixelate {
                                    capsule(ui, |ui| {
                                        for (idx, &(name, rgba)) in QUICK_COLORS.iter().enumerate() {
                                            if color_swatch(
                                                ui,
                                                rgba,
                                                state.color_index == idx,
                                                name,
                                            ) {
                                                cmd = Some(EditorCommand::SelectColor(idx));
                                            }
                                        }
                                    });
                                }

                                capsule(ui, |ui| {
                                    for &size in StrokeSize::ALL {
                                        let tip = if state.tool == EditTool::Pixelate {
                                            format!(
                                                "Bloque {} ({} px)",
                                                size.label(),
                                                size.pixelate_block(state.image_size)
                                            )
                                        } else {
                                            format!(
                                                "Grosor {} ({} px)",
                                                size.label(),
                                                size.stroke_px(state.image_size)
                                            )
                                        };
                                        if editor_pill_button(
                                            ui,
                                            None,
                                            size.label(),
                                            true,
                                            state.stroke_size == size,
                                            false,
                                            &tip,
                                        ) {
                                            cmd = Some(EditorCommand::SelectStroke(size));
                                        }
                                    }
                                });

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.weak("Arrastra sobre la imagen · Rueda: zoom · Botón central o Espacio+arrastre: mover");
                                });
                            }
                        }
                    });
                });
        });

    let rect = panel.response.rect;
    ui.painter().hline(
        rect.x_range(),
        rect.top(),
        Stroke::new(1.0, Color32::from_rgb(40, 45, 54)),
    );
    cmd
}

fn aspect_more_menu(ui: &mut Ui, current: AspectRatio) -> Option<AspectRatio> {
    let more_active = AspectRatio::MORE.contains(&current);
    let label = if more_active {
        format!("{} ▾", current.label())
    } else {
        "Más ▾".to_owned()
    };
    let font = FontId::proportional(12.0);
    let galley = ui.painter().layout_no_wrap(label, font, Color32::WHITE);
    let width = galley.size().x + 14.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, 24.0), Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    if more_active {
        ui.painter().rect(
            rect,
            6,
            Color32::from_rgb(24, 72, 74),
            Stroke::new(1.0, super::ACCENT),
            egui::StrokeKind::Inside,
        );
    } else if open || response.hovered() {
        ui.painter()
            .rect_filled(rect, 6, Color32::from_rgb(47, 53, 63));
    }
    let fg = if more_active {
        super::ACCENT
    } else if open || response.hovered() {
        Color32::WHITE
    } else {
        Color32::from_rgb(206, 214, 224)
    };
    ui.painter()
        .galley(rect.center() - galley.size() * 0.5, galley, fg);
    let mut chosen = None;
    egui::Popup::menu(&response).show(|ui| {
        ui.set_min_width(110.0);
        for &aspect in AspectRatio::MORE {
            if menu_row(ui, Icon::Crop, aspect.label(), "", true, current == aspect) {
                chosen = Some(aspect);
                ui.close();
            }
        }
    });
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Más proporciones de aspecto");
    chosen
}

fn editor_icon_button(ui: &mut Ui, icon: Icon, enabled: bool, tooltip: &str) -> bool {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(26.0, 24.0), sense);
    let hovered = enabled && response.hovered();
    if hovered {
        let fill = if response.is_pointer_button_down_on() {
            Color32::from_rgb(56, 63, 75)
        } else {
            Color32::from_rgb(47, 53, 63)
        };
        ui.painter().rect_filled(rect, 6, fill);
    }
    let fg = if !enabled {
        Color32::from_gray(92)
    } else if hovered {
        Color32::from_rgb(238, 242, 248)
    } else {
        Color32::from_rgb(198, 206, 218)
    };
    icons::paint(
        icon,
        ui.painter(),
        Rect::from_center_size(rect.center(), vec2(14.0, 14.0)),
        fg,
    );
    let clicked = enabled && response.clicked();
    let response = if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    };
    if !tooltip.is_empty() {
        response.on_hover_text(tooltip);
    }
    clicked
}

fn editor_pill_button(
    ui: &mut Ui,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
    active: bool,
    accent_fill: bool,
    tooltip: &str,
) -> bool {
    let font = FontId::proportional(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, Color32::WHITE);
    let icon_pad = if icon.is_some() { 18.0 } else { 0.0 };
    let width = galley.size().x + 14.0 + icon_pad;
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 24.0), sense);
    let hovered = enabled && response.hovered();
    let down = enabled && response.is_pointer_button_down_on();

    if accent_fill && enabled {
        let fill = if down {
            Color32::from_rgb(90, 198, 186)
        } else if hovered {
            Color32::from_rgb(132, 232, 220)
        } else {
            super::ACCENT
        };
        ui.painter().rect_filled(rect, 6, fill);
    } else if active && enabled {
        ui.painter().rect(
            rect,
            6,
            Color32::from_rgb(24, 72, 74),
            Stroke::new(1.0, super::ACCENT),
            egui::StrokeKind::Inside,
        );
    } else if hovered {
        let fill = if down {
            Color32::from_rgb(56, 63, 75)
        } else {
            Color32::from_rgb(47, 53, 63)
        };
        ui.painter().rect_filled(rect, 6, fill);
    } else if accent_fill {
        ui.painter()
            .rect_filled(rect, 6, Color32::from_rgb(35, 40, 48));
    }

    let fg = if !enabled {
        Color32::from_gray(92)
    } else if accent_fill {
        Color32::from_rgb(9, 28, 31)
    } else if active {
        super::ACCENT
    } else if hovered {
        Color32::WHITE
    } else {
        Color32::from_rgb(206, 214, 224)
    };

    if let Some(ic) = icon {
        icons::paint(
            ic,
            ui.painter(),
            Rect::from_center_size(pos2(rect.left() + 13.0, rect.center().y), vec2(13.0, 13.0)),
            fg,
        );
    }
    ui.painter().galley(
        pos2(
            rect.left() + 7.0 + icon_pad,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        fg,
    );
    let clicked = enabled && response.clicked();
    let response = if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    };
    if !tooltip.is_empty() {
        response.on_hover_text(tooltip);
    }
    clicked
}

fn color_swatch(ui: &mut Ui, rgba: [u8; 4], selected: bool, name: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
    let fill = Color32::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3]);
    let radius = if selected || response.hovered() {
        8.0
    } else {
        7.0
    };
    ui.painter().circle(
        rect.center(),
        radius,
        fill,
        Stroke::new(
            if selected { 2.0 } else { 1.0 },
            if selected {
                super::ACCENT
            } else {
                Color32::from_rgb(90, 98, 112)
            },
        ),
    );
    let clicked = response.clicked();
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(name);
    clicked
}

#[derive(Clone, Copy)]
enum DialogButtonStyle {
    Primary,
    Secondary,
    Warning,
}

fn dialog_button(ui: &mut Ui, label: &str, primary: bool) -> bool {
    let style = if primary {
        DialogButtonStyle::Primary
    } else {
        DialogButtonStyle::Secondary
    };
    dialog_button_styled(ui, label, style)
}

fn dialog_button_styled(ui: &mut Ui, label: &str, style: DialogButtonStyle) -> bool {
    let font = FontId::proportional(13.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, Color32::WHITE);
    let width = galley.size().x + 24.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click());
    let hovered = response.hovered();
    let down = response.is_pointer_button_down_on();
    let (fill, stroke, fg) = match style {
        DialogButtonStyle::Primary => {
            let bg = if down {
                Color32::from_rgb(90, 198, 186)
            } else if hovered {
                Color32::from_rgb(132, 232, 220)
            } else {
                super::ACCENT
            };
            (bg, Stroke::NONE, Color32::from_rgb(9, 28, 31))
        }
        DialogButtonStyle::Warning => {
            let bg = if down {
                Color32::from_rgb(198, 96, 78)
            } else if hovered {
                Color32::from_rgb(240, 138, 116)
            } else {
                Color32::from_rgb(220, 114, 94)
            };
            (bg, Stroke::NONE, Color32::from_rgb(24, 11, 10))
        }
        DialogButtonStyle::Secondary => {
            let bg = if down {
                Color32::from_rgb(56, 63, 75)
            } else if hovered {
                Color32::from_rgb(47, 53, 63)
            } else {
                Color32::from_rgb(37, 41, 48)
            };
            (
                bg,
                Stroke::new(1.0, Color32::from_rgb(64, 71, 84)),
                Color32::from_rgb(220, 226, 234),
            )
        }
    };
    ui.painter()
        .rect(rect, 7, fill, stroke, egui::StrokeKind::Inside);
    ui.painter().galley(
        pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        fg,
    );
    let clicked = response.clicked();
    response.on_hover_cursor(CursorIcon::PointingHand);
    clicked
}
