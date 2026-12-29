//! Coordinación de los eventos, la carga asíncrona, el lienzo y el modo edición.

use std::{io, path::PathBuf, sync::Arc};

use eframe::egui::{
    self, Align2, Color32, ColorImage, Context, CursorIcon, FontId, Key, Painter, PointerButton,
    Pos2, Rect, Sense, Stroke, TextureHandle, TextureOptions, Ui, ViewportCommand, pos2, vec2,
};
use image::DynamicImage;

use crate::{
    actions::{self, Action},
    config::{Config, SortMode},
    editor::{
        self, EditOp, EditTool, EditorSession, QUICK_COLORS, SaveFormat, rgba_has_alpha,
        save_image_atomic,
    },
    image_loader::{
        AnimationPlayer, AnimationTick, Decoded, ImageLoader, Metadata, PageContent, Selection,
    },
    ui::{
        ACCENT,
        crop_overlay::{
            AnnotationOverlayState, AnnotationStyle, CanvasGeometry, CropOverlayState, CropParams,
        },
        icons::Icon,
        status_bar::{self, Notice, StatusState},
        toolbar::{
            self, AssocDialogChoice, EDITOR_HEIGHT, EditorBarState, EditorCommand, OverwriteChoice,
            ToolbarState, TrashChoice, UnsavedChoice,
        },
    },
    viewport::Viewport,
};

struct Displayed {
    image: Arc<Decoded>,
    texture: TextureHandle,
    view: Viewport,
}

struct EditWorkspace {
    session: EditorSession,
    crop: CropOverlayState,
    annotation: AnnotationOverlayState,
    straighten_deg: f32,
    edit_has_alpha: bool,
}

#[derive(Clone)]
enum PendingLeave {
    ExitEdit,
    Load(Selection),
    CloseWindow,
}

enum ModalDialog {
    WindowsAssoc {
        exe_path: String,
        in_target_dir: bool,
    },
    OverwriteSave {
        dest: PathBuf,
        file_name: String,
    },
    UnsavedChanges {
        file_name: String,
        pending: PendingLeave,
    },
    MoveToTrash {
        path: PathBuf,
        file_name: String,
        has_unsaved_edits: bool,
    },
}

pub struct FastView {
    config: Config,
    initial_path: Option<PathBuf>,
    pending_edit_on_load: bool,
    loader: ImageLoader,
    loading: bool,
    displayed: Option<Displayed>,
    animation: Option<AnimationPlayer>,
    edit: Option<EditWorkspace>,
    position: usize,
    count: usize,
    checker: TextureHandle,
    notice: Option<Notice>,
    toolbar_peek_rect: Option<Rect>,
    windows_registered: bool,
    modal: Option<ModalDialog>,
    allow_close_once: bool,
    icons_verified: bool,
}

impl FastView {
    pub fn new(
        ctx: &Context,
        initial_path: Option<PathBuf>,
        open_in_edit: bool,
    ) -> io::Result<Self> {
        ctx.set_theme(egui::Theme::Dark);
        ctx.global_style_mut(|style| {
            style.interaction.selectable_labels = false;
            style.spacing.button_padding = vec2(9., 5.);
            style.spacing.interact_size.y = 26.;
            style.visuals.panel_fill = Color32::from_rgb(26, 29, 35);
            style.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(37, 41, 48);
            style.visuals.selection.bg_fill = Color32::from_rgb(24, 82, 81);
            style.visuals.selection.stroke = Stroke::new(1., ACCENT);
        });
        let a = Color32::from_gray(57);
        let b = Color32::from_gray(79);
        let checker = ctx.load_texture(
            "alpha",
            ColorImage::new([2, 2], vec![a, b, b, a]),
            TextureOptions::NEAREST_REPEAT,
        );
        #[cfg(windows)]
        let windows_registered = crate::windows_assoc::is_registered_for_current_exe();
        #[cfg(not(windows))]
        let windows_registered = false;

        #[cfg(windows)]
        crate::windows_assoc::ensure_window_icons(include_bytes!("../assets/icon.ico"));

        let config = Config::load();
        let loader = ImageLoader::new(ctx.clone(), config.sort_mode)?;
        let pending_edit_on_load = open_in_edit && initial_path.is_some();

        Ok(Self {
            config,
            initial_path,
            pending_edit_on_load,
            loader,
            loading: false,
            displayed: None,
            animation: None,
            edit: None,
            position: 0,
            count: 0,
            checker,
            notice: None,
            toolbar_peek_rect: None,
            windows_registered,
            modal: None,
            allow_close_once: false,
            icons_verified: false,
        })
    }

    fn has_unsaved_edits(&self) -> bool {
        self.edit
            .as_ref()
            .is_some_and(|workspace| workspace.session.is_dirty())
    }

    fn load(&mut self, ctx: &Context, selection: Selection) {
        if !matches!(selection, Selection::RefreshSaved(_)) {
            self.stop_animation(ctx, false);
        }
        let limit = ctx.input(|i| i.max_texture_side);
        match self.loader.request(selection, limit) {
            Ok(()) => {
                self.loading = true;
                self.notice = None;
            }
            Err(error) => self.notice = Some(Notice::new(Err(error))),
        }
    }

    fn stop_animation(&mut self, ctx: &Context, restore_first_frame: bool) {
        let had_anim = self.animation.take().is_some();
        if had_anim
            && restore_first_frame
            && let Some(display) = &mut self.displayed
        {
            let max_side = ctx
                .input(|i| i.max_texture_side)
                .clamp(1, u32::MAX as usize) as u32;
            let preview = display.image.preview(max_side);
            display.texture.set(
                preview,
                TextureOptions {
                    magnification: egui::TextureFilter::Nearest,
                    ..TextureOptions::LINEAR
                },
            );
        }
    }

    fn toggle_playback(&mut self, ctx: &Context) {
        if self.edit.is_some() {
            return;
        }
        let Some(display) = &self.displayed else {
            return;
        };
        if !display.image.meta.is_animated {
            return;
        }
        if let Some(anim) = &mut self.animation {
            let next = !anim.is_playing();
            anim.set_playing(next, ctx);
        } else {
            let max_side = ctx
                .input(|i| i.max_texture_side)
                .clamp(1, u32::MAX as usize) as u32;
            match AnimationPlayer::start(ctx, display.image.meta.path.clone(), max_side) {
                Ok(player) => {
                    self.animation = Some(player);
                    ctx.request_repaint();
                }
                Err(err) => {
                    self.notice = Some(Notice::new(Err(format!(
                        "No se pudo iniciar la animación · {err}"
                    ))));
                }
            }
        }
    }

    fn set_sort_mode(&mut self, mode: SortMode, ctx: &Context) {
        if self.config.sort_mode != mode {
            self.config.sort_mode = mode;
            let _ = self.config.save();
        }
        let limit = ctx.input(|i| i.max_texture_side);
        if let Err(err) = self.loader.request(Selection::SetSortMode(mode), limit) {
            self.notice = Some(Notice::new(Err(err)));
        } else {
            self.notice = Some(Notice::info(format!("Orden: {}", mode.label())));
        }
    }

    fn receive(&mut self, ctx: &Context) {
        let Some(page) = self.loader.poll() else {
            return;
        };
        self.loading = false;
        self.position = page.position;
        self.count = page.count;
        match page.content {
            PageContent::Reordered => {}
            PageContent::Image {
                decoded: image,
                preview,
                is_reload,
            } => {
                if is_reload && let Some(display) = &mut self.displayed {
                    self.animation = None;
                    let same_dims = display.image.pixels.width() == image.pixels.width()
                        && display.image.pixels.height() == image.pixels.height();
                    display.image = image;
                    if let Some(workspace) = &mut self.edit {
                        if !workspace.session.is_dirty() {
                            let limit = ctx.input(|i| i.max_texture_side);
                            workspace
                                .session
                                .mark_saved(&display.image.pixels, limit.min(2048) as u32);
                            workspace.straighten_deg = 0.0;
                            let dims = workspace.session.logical_dimensions();
                            workspace.crop.sync_bounds(dims, workspace.session.aspect);
                            workspace.edit_has_alpha = display.image.pixels.has_alpha();
                            display.texture.set(
                                preview,
                                TextureOptions {
                                    magnification: egui::TextureFilter::Nearest,
                                    ..TextureOptions::LINEAR
                                },
                            );
                            if !same_dims {
                                display.view.reset(dims.0, dims.1);
                            }
                        }
                    } else {
                        display.texture.set(
                            preview,
                            TextureOptions {
                                magnification: egui::TextureFilter::Nearest,
                                ..TextureOptions::LINEAR
                            },
                        );
                        if !same_dims {
                            display
                                .view
                                .reset(display.image.pixels.width(), display.image.pixels.height());
                        }
                    }
                    return;
                }

                self.animation = None;
                self.edit = None;
                let view = match &self.displayed {
                    Some(prev) => {
                        let mut view = prev.view;
                        view.reset(image.pixels.width(), image.pixels.height());
                        view
                    }
                    None => Viewport::new(image.pixels.width(), image.pixels.height()),
                };
                let texture = ctx.load_texture(
                    "image",
                    preview,
                    TextureOptions {
                        magnification: egui::TextureFilter::Nearest,
                        ..TextureOptions::LINEAR
                    },
                );
                self.displayed = Some(Displayed {
                    image,
                    texture,
                    view,
                });
                if std::mem::take(&mut self.pending_edit_on_load) {
                    self.enter_edit_mode(ctx);
                }
            }
            PageContent::Empty => {
                self.pending_edit_on_load = false;
                self.animation = None;
                self.edit = None;
                self.displayed = None;
            }
            PageContent::Error(error) => {
                self.pending_edit_on_load = false;
                self.notice = Some(Notice::new(Err(error)));
                self.animation = None;
                self.edit = None;
                self.displayed = None;
            }
        }
    }

    fn enter_edit_mode(&mut self, ctx: &Context) {
        self.stop_animation(ctx, true);
        let Some(display) = &mut self.displayed else {
            return;
        };
        if self.edit.is_some() {
            return;
        }
        let max_side = ctx.input(|i| i.max_texture_side).min(2048) as u32;
        let mut session =
            EditorSession::new(&display.image.pixels, &display.image.meta.path, max_side);
        session.color_index = self
            .config
            .last_annotation_color
            .min(QUICK_COLORS.len().saturating_sub(1));
        session.stroke_size = self.config.last_stroke_size;
        let initial_turns = display.view.turns();
        if initial_turns != 0 {
            match initial_turns {
                1 => session.push(EditOp::Rotate90 { clockwise: true }),
                2 => {
                    session.push(EditOp::Rotate90 { clockwise: true });
                    session.push(EditOp::Rotate90 { clockwise: true });
                }
                3 => session.push(EditOp::Rotate90 { clockwise: false }),
                _ => {}
            }
        }
        let dims = session.logical_dimensions();
        let edit_has_alpha = display.image.pixels.has_alpha();
        let mut workspace = EditWorkspace {
            session,
            crop: CropOverlayState::new(dims),
            annotation: AnnotationOverlayState::default(),
            straighten_deg: 0.0,
            edit_has_alpha,
        };
        if initial_turns != 0 {
            let preview_rgba = workspace.session.render_preview();
            let (pw, ph) = preview_rgba.dimensions();
            workspace.edit_has_alpha = rgba_has_alpha(&preview_rgba);
            display.texture.set(
                ColorImage::from_rgba_unmultiplied(
                    [pw as usize, ph as usize],
                    preview_rgba.as_raw(),
                ),
                TextureOptions {
                    magnification: egui::TextureFilter::Nearest,
                    ..TextureOptions::LINEAR
                },
            );
            display.view.reset(dims.0, dims.1);
        }
        self.edit = Some(workspace);
    }

    fn exit_edit_mode(&mut self, ctx: &Context) {
        let Some(workspace) = self.edit.take() else {
            return;
        };
        let had_edits = workspace.session.is_dirty();
        if let Some(display) = &mut self.displayed
            && had_edits
        {
            let max_side = ctx
                .input(|i| i.max_texture_side)
                .clamp(1, u32::MAX as usize) as u32;
            let preview = display.image.preview(max_side);
            display.texture.set(
                preview,
                TextureOptions {
                    magnification: egui::TextureFilter::Nearest,
                    ..TextureOptions::LINEAR
                },
            );
            display
                .view
                .reset(display.image.pixels.width(), display.image.pixels.height());
        }
    }

    fn refresh_edit_preview(&mut self, reset_view_if_resized: bool) {
        let Some(display) = &mut self.displayed else {
            return;
        };
        let Some(workspace) = &mut self.edit else {
            return;
        };
        let preview_rgba = workspace.session.render_preview();
        let (pw, ph) = preview_rgba.dimensions();
        workspace.edit_has_alpha = rgba_has_alpha(&preview_rgba);
        display.texture.set(
            ColorImage::from_rgba_unmultiplied([pw as usize, ph as usize], preview_rgba.as_raw()),
            TextureOptions {
                magnification: egui::TextureFilter::Nearest,
                ..TextureOptions::LINEAR
            },
        );
        let logical = workspace.session.logical_dimensions();
        if reset_view_if_resized {
            display.view.reset(logical.0, logical.1);
        }
        workspace
            .crop
            .sync_bounds(logical, workspace.session.aspect);
    }

    fn apply_editor_command(&mut self, cmd: EditorCommand, ctx: &Context, frame: &eframe::Frame) {
        match cmd {
            EditorCommand::SelectTool(tool) => {
                if let Some(workspace) = &mut self.edit {
                    workspace.session.tool = tool;
                    workspace.annotation.clear();
                    if tool == EditTool::Crop {
                        let dims = workspace.session.logical_dimensions();
                        workspace.crop.sync_bounds(dims, workspace.session.aspect);
                    }
                }
            }
            EditorCommand::SelectAspect(aspect) => {
                if let Some(workspace) = &mut self.edit {
                    workspace.session.aspect = aspect;
                    let dims = workspace.session.logical_dimensions();
                    workspace.crop.apply_aspect(aspect, dims);
                }
            }
            EditorCommand::ApplyCrop => {
                let Some(workspace) = &mut self.edit else {
                    return;
                };
                if workspace.crop.is_full_image() {
                    self.notice = Some(Notice::info("Ajusta los bordes del recorte primero"));
                    return;
                }
                let rect = workspace.crop.to_crop_rect();
                workspace.session.push(EditOp::Crop(rect));
                workspace.straighten_deg = workspace.session.current_straighten_degrees();
                self.refresh_edit_preview(true);
            }
            EditorCommand::RotateLeft | EditorCommand::RotateRight => {
                let Some(workspace) = &mut self.edit else {
                    return;
                };
                let clockwise = cmd == EditorCommand::RotateRight;
                workspace.session.push(EditOp::Rotate90 { clockwise });
                workspace.straighten_deg = workspace.session.current_straighten_degrees();
                self.refresh_edit_preview(true);
            }
            EditorCommand::FlipH | EditorCommand::FlipV => {
                let Some(workspace) = &mut self.edit else {
                    return;
                };
                workspace.session.push(if cmd == EditorCommand::FlipH {
                    EditOp::FlipH
                } else {
                    EditOp::FlipV
                });
                workspace.straighten_deg = workspace.session.current_straighten_degrees();
                self.refresh_edit_preview(false);
            }
            EditorCommand::StraightenPreview(deg) => {
                let Some(workspace) = &mut self.edit else {
                    return;
                };
                workspace.straighten_deg = deg.clamp(-45.0, 45.0);
                workspace
                    .session
                    .set_straighten_live(workspace.straighten_deg);
                self.refresh_edit_preview(true);
            }
            EditorCommand::StraightenCommit(deg) => {
                let Some(workspace) = &mut self.edit else {
                    return;
                };
                workspace.straighten_deg = deg.clamp(-45.0, 45.0);
                workspace
                    .session
                    .commit_straighten(workspace.straighten_deg);
                workspace.straighten_deg = workspace.session.current_straighten_degrees();
                self.refresh_edit_preview(true);
            }
            EditorCommand::ToggleStraightenBg => {
                let Some(workspace) = &mut self.edit else {
                    return;
                };
                let next = !workspace.session.straighten_dark_bg;
                workspace.session.set_straighten_dark_bg(next);
                self.refresh_edit_preview(false);
            }
            EditorCommand::SelectColor(idx) => {
                let clamped = idx.min(QUICK_COLORS.len().saturating_sub(1));
                if let Some(workspace) = &mut self.edit {
                    workspace.session.color_index = clamped;
                }
                if self.config.last_annotation_color != clamped {
                    self.config.last_annotation_color = clamped;
                    let _ = self.config.save();
                }
            }
            EditorCommand::SelectStroke(size) => {
                if let Some(workspace) = &mut self.edit {
                    workspace.session.stroke_size = size;
                }
                if self.config.last_stroke_size != size {
                    self.config.last_stroke_size = size;
                    let _ = self.config.save();
                }
            }
            EditorCommand::Undo => {
                let Some(workspace) = &mut self.edit else {
                    return;
                };
                let prev_dims = workspace.session.logical_dimensions();
                if workspace.session.undo() {
                    workspace.straighten_deg = workspace.session.current_straighten_degrees();
                    let next_dims = workspace.session.logical_dimensions();
                    self.refresh_edit_preview(prev_dims != next_dims);
                }
            }
            EditorCommand::Redo => {
                let Some(workspace) = &mut self.edit else {
                    return;
                };
                let prev_dims = workspace.session.logical_dimensions();
                if workspace.session.redo() {
                    workspace.straighten_deg = workspace.session.current_straighten_degrees();
                    let next_dims = workspace.session.logical_dimensions();
                    self.refresh_edit_preview(prev_dims != next_dims);
                }
            }
            EditorCommand::Revert => {
                let Some(workspace) = &mut self.edit else {
                    return;
                };
                let prev_dims = workspace.session.logical_dimensions();
                if workspace.session.revert() {
                    workspace.straighten_deg = 0.0;
                    let next_dims = workspace.session.logical_dimensions();
                    self.refresh_edit_preview(prev_dims != next_dims);
                    self.notice = Some(Notice::info("Cambios revertidos"));
                }
            }
            EditorCommand::Save => self.request_overwrite_save(ctx, frame),
            EditorCommand::SaveAs => {
                let _ = self.run_save_as(ctx, frame, None);
            }
            EditorCommand::Done => self.request_leave(PendingLeave::ExitEdit, ctx),
        }
    }

    fn request_overwrite_save(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let Some(display) = &self.displayed else {
            return;
        };
        if !self.has_unsaved_edits() {
            return;
        }
        let path = display.image.meta.path.clone();
        if SaveFormat::from_path(&path).is_some() {
            self.modal = Some(ModalDialog::OverwriteSave {
                dest: path,
                file_name: display.image.meta.name.clone(),
            });
        } else {
            let _ = self.run_save_as(ctx, frame, None);
        }
    }

    fn run_save_as(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        after: Option<PendingLeave>,
    ) -> bool {
        let Some(current_path) = self.displayed.as_ref().map(|d| d.image.meta.path.clone()) else {
            return false;
        };
        let Some(dest) = editor::pick_save_as_path(frame, &current_path) else {
            return false;
        };
        self.save_edited_to(dest, ctx, after)
    }

    fn save_edited_to(
        &mut self,
        dest: PathBuf,
        ctx: &Context,
        after: Option<PendingLeave>,
    ) -> bool {
        let (rendered, format, bytes) = {
            let Some(display) = &self.displayed else {
                return false;
            };
            let Some(workspace) = &self.edit else {
                return false;
            };
            match save_image_atomic(&display.image.pixels, workspace.session.ops(), &dest) {
                Ok(res) => res,
                Err(error) => {
                    self.notice = Some(Notice::new(Err(error)));
                    return false;
                }
            }
        };

        let name = dest
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let original_size = rendered.dimensions();
        let new_decoded = Arc::new(Decoded {
            meta: Metadata {
                path: dest.clone(),
                name: name.clone(),
                original_size,
                bytes,
                format: format.label(),
                is_animated: false,
            },
            pixels: DynamicImage::ImageRgba8(rendered),
        });

        if let Some(display) = &mut self.displayed {
            display.image = Arc::clone(&new_decoded);
            let max_side = ctx
                .input(|i| i.max_texture_side)
                .clamp(1, u32::MAX as usize) as u32;
            let preview = display.image.preview(max_side);
            display.texture.set(
                preview,
                TextureOptions {
                    magnification: egui::TextureFilter::Nearest,
                    ..TextureOptions::LINEAR
                },
            );
            display.view.reset(original_size.0, original_size.1);
            if let Some(workspace) = &mut self.edit {
                workspace
                    .session
                    .mark_saved(&display.image.pixels, max_side.min(2048));
                workspace.straighten_deg = 0.0;
                workspace.edit_has_alpha = display.image.pixels.has_alpha();
                workspace
                    .crop
                    .reset(original_size, workspace.session.aspect);
            }
        }

        let limit = ctx.input(|i| i.max_texture_side);
        let _ = self
            .loader
            .request(Selection::RefreshSaved(dest.clone()), limit);

        self.notice = Some(Notice::info(format!("Guardado · {name}")));
        if let Some(pending) = after {
            self.execute_pending_leave(pending, ctx);
        }
        true
    }

    fn request_leave(&mut self, pending: PendingLeave, ctx: &Context) {
        if self.has_unsaved_edits() {
            let file_name = self
                .displayed
                .as_ref()
                .map_or_else(|| "imagen".to_owned(), |d| d.image.meta.name.clone());
            self.modal = Some(ModalDialog::UnsavedChanges { file_name, pending });
        } else {
            self.execute_pending_leave(pending, ctx);
        }
    }

    fn execute_pending_leave(&mut self, pending: PendingLeave, ctx: &Context) {
        match pending {
            PendingLeave::ExitEdit => self.exit_edit_mode(ctx),
            PendingLeave::Load(selection) => {
                self.exit_edit_mode(ctx);
                self.load(ctx, selection);
            }
            PendingLeave::CloseWindow => {
                self.edit = None;
                self.allow_close_once = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    fn act(&mut self, action: Action, ctx: &Context, frame: &eframe::Frame) {
        match action {
            Action::Open => {
                if let Some(path) = actions::open(frame) {
                    self.request_leave(PendingLeave::Load(Selection::Open(path)), ctx);
                }
            }
            Action::Previous | Action::Next => {
                if self.count > 1 {
                    let step = Selection::Step(if action == Action::Next { 1 } else { -1 });
                    if self.edit.is_some() {
                        self.request_leave(PendingLeave::Load(step), ctx);
                    } else {
                        self.load(ctx, step);
                    }
                }
            }
            Action::Toolbar => {
                self.config.toolbar = !self.config.toolbar;
                self.toolbar_peek_rect = None;
                let _ = self.config.save();
                self.notice = if self.config.toolbar {
                    None
                } else {
                    Some(Notice::hint(
                        "Barra oculta — pulsa T o clic derecho para mostrarla",
                    ))
                };
            }
            Action::Grid => {
                self.config.alpha_grid = !self.config.alpha_grid;
                let _ = self.config.save();
            }
            Action::ToggleSortMode => {
                let next = self.config.sort_mode.toggled();
                self.set_sort_mode(next, ctx);
            }
            Action::SetSortMode(mode) => self.set_sort_mode(mode, ctx),
            Action::TogglePlayback => self.toggle_playback(ctx),
            Action::DeleteToTrash => self.prompt_move_to_trash(),
            Action::Edit => {
                if self.edit.is_some() {
                    self.request_leave(PendingLeave::ExitEdit, ctx);
                } else if self.displayed.is_some() {
                    self.enter_edit_mode(ctx);
                }
            }
            Action::Undo => {
                if self.edit.is_some() {
                    self.apply_editor_command(EditorCommand::Undo, ctx, frame);
                }
            }
            Action::Redo => {
                if self.edit.is_some() {
                    self.apply_editor_command(EditorCommand::Redo, ctx, frame);
                }
            }
            Action::Save => {
                if self.edit.is_some() {
                    self.apply_editor_command(EditorCommand::Save, ctx, frame);
                }
            }
            Action::SaveAs => {
                if self.edit.is_some() {
                    self.apply_editor_command(EditorCommand::SaveAs, ctx, frame);
                }
            }
            Action::PromptDefaultViewer => self.open_assoc_dialog(),
            Action::OpenWindowsDefaultApps => self.open_windows_default_apps(),
            Action::UnregisterWindowsAssoc => self.unregister_windows_assoc(),
            Action::Fullscreen | Action::Escape => {
                if action == Action::Escape && self.edit.is_some() {
                    self.request_leave(PendingLeave::ExitEdit, ctx);
                    return;
                }
                let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                if action == Action::Escape && !fullscreen {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                } else {
                    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!fullscreen));
                }
            }
            Action::RotateLeft | Action::RotateRight if self.edit.is_some() => {
                let cmd = if action == Action::RotateRight {
                    EditorCommand::RotateRight
                } else {
                    EditorCommand::RotateLeft
                };
                self.apply_editor_command(cmd, ctx, frame);
            }
            Action::CopyImage if self.edit.is_some() => {
                if let (Some(display), Some(workspace)) = (&self.displayed, &self.edit) {
                    let rendered = workspace.session.render_full(&display.image.pixels);
                    let dyn_img = DynamicImage::ImageRgba8(rendered);
                    self.notice = Some(Notice::new(
                        actions::copy_image(&dyn_img, 0)
                            .map(|()| "Imagen editada copiada")
                            .map_err(|e| format!("No se pudo copiar la imagen · {e}")),
                    ));
                }
            }
            _ => {
                let Some(display) = &mut self.displayed else {
                    return;
                };
                let result = display.apply(action, ctx);
                if let Some(result) = result {
                    self.notice = Some(Notice::new(result));
                }
            }
        }
    }

    fn prompt_move_to_trash(&mut self) {
        let Some(display) = &self.displayed else {
            return;
        };
        self.modal = Some(ModalDialog::MoveToTrash {
            path: display.image.meta.path.clone(),
            file_name: display.image.meta.name.clone(),
            has_unsaved_edits: self.has_unsaved_edits(),
        });
    }

    fn confirm_move_to_trash(&mut self, path: PathBuf, file_name: &str, ctx: &Context) {
        match actions::move_to_trash(&path) {
            Ok(()) => {
                self.stop_animation(ctx, false);
                self.edit = None;
                self.load(ctx, Selection::RemoveDeleted(path));
                self.notice = Some(Notice::info(format!("Movida a la Papelera: {file_name}")));
            }
            Err(error) => {
                self.notice = Some(Notice::new(Err(error)));
            }
        }
    }

    fn open_assoc_dialog(&mut self) {
        #[cfg(windows)]
        match crate::windows_assoc::inspect_current_exe() {
            Ok(info) => {
                self.windows_registered = crate::windows_assoc::is_registered_for_current_exe();
                self.modal = Some(ModalDialog::WindowsAssoc {
                    exe_path: info.display_path,
                    in_target_dir: info.in_target_dir,
                });
            }
            Err(error) => self.notice = Some(Notice::new(Err(error))),
        }
        #[cfg(not(windows))]
        {
            self.notice = Some(Notice::new(Err(
                "El registro de asociaciones solo está disponible en Windows".to_owned(),
            )));
        }
    }

    fn confirm_windows_registration(&mut self) {
        self.modal = None;
        #[cfg(windows)]
        {
            let result = crate::windows_assoc::register_and_open_settings();
            self.windows_registered = crate::windows_assoc::is_registered_for_current_exe();
            self.notice = Some(match result {
                Ok(_) => Notice::info("Registro de Windows completado · Configuración abierta"),
                Err(error) => Notice::new(Err(error)),
            });
        }
    }

    fn open_windows_default_apps(&mut self) {
        #[cfg(windows)]
        {
            self.notice = Some(match crate::windows_assoc::open_default_apps_settings() {
                Ok(()) => Notice::info("Configuración de apps abierta"),
                Err(error) => Notice::new(Err(error)),
            });
        }
    }

    fn unregister_windows_assoc(&mut self) {
        #[cfg(windows)]
        {
            let result = crate::windows_assoc::unregister();
            self.windows_registered = crate::windows_assoc::is_registered_for_current_exe();
            self.notice = Some(match result {
                Ok(()) => Notice::info("Registro de Windows eliminado"),
                Err(error) => Notice::new(Err(error)),
            });
        }
    }

    fn toolbar_state(&self) -> ToolbarState {
        let (is_fit, is_actual_size) = self.displayed.as_ref().map_or((false, false), |d| {
            (d.view.is_fit(), d.view.is_actual_size())
        });
        ToolbarState {
            loaded: self.displayed.is_some(),
            multiple: self.count > 1,
            alpha_grid: self.config.alpha_grid,
            is_fit,
            is_actual_size,
            editing: self.edit.is_some(),
            windows_registered: self.windows_registered,
            sort_mode: self.config.sort_mode,
            is_animated: self
                .displayed
                .as_ref()
                .is_some_and(|d| d.image.meta.is_animated),
            anim_playing: self
                .animation
                .as_ref()
                .is_some_and(AnimationPlayer::is_playing),
        }
    }

    fn canvas(&mut self, ui: &mut Ui, frame: &eframe::Frame, modal_open: bool) {
        let editor_reserved = if self.edit.is_some() {
            EDITOR_HEIGHT
        } else {
            0.0
        };
        let size = vec2(
            ui.available_width(),
            (ui.available_height() - status_bar::HEIGHT - editor_reserved).max(0.),
        );
        let sense = if self.displayed.is_some() {
            Sense::click_and_drag()
        } else {
            Sense::click()
        };
        let (response, painter) = ui.allocate_painter(size, sense);
        let rect = response.rect;
        painter.rect_filled(rect, 0, self.config.background);
        let mut hovered_edge_nav = false;
        let mut committed_annotation = None;

        if let Some(display) = &mut self.displayed {
            display.view.set_canvas(rect, ui.ctx().pixels_per_point());
            let editing = self.edit.is_some();
            if !modal_open {
                let space_held = ui.input(|i| i.key_down(Key::Space));
                let transform_tool = self
                    .edit
                    .as_ref()
                    .is_some_and(|w| w.session.tool == EditTool::Transform);
                let pan_drag = response.dragged_by(PointerButton::Middle)
                    || (editing && space_held && response.dragged_by(PointerButton::Primary))
                    || (!editing && response.dragged_by(PointerButton::Primary))
                    || (editing && transform_tool && response.dragged_by(PointerButton::Primary));

                if pan_drag {
                    display.view.pan(response.drag_delta());
                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                } else if !editing && response.double_clicked_by(PointerButton::Primary) {
                    display.view.toggle_fit_actual();
                } else if response.hovered()
                    && !response.context_menu_opened()
                    && (!editing || space_held || transform_tool)
                {
                    ui.ctx().set_cursor_icon(CursorIcon::Grab);
                }

                if let Some(cursor) = ui
                    .input(|i| i.pointer.hover_pos())
                    .filter(|p| rect.contains(*p))
                {
                    let factor =
                        ui.input(|i| (i.smooth_scroll_delta().y * 0.004).exp() * i.zoom_delta());
                    if factor != 1.0 {
                        display.view.zoom_at(factor, Some(cursor));
                    }
                }
            }

            let checker = if self.config.alpha_grid {
                let has_alpha = self
                    .edit
                    .as_ref()
                    .map_or_else(|| display.image.pixels.has_alpha(), |w| w.edit_has_alpha);
                has_alpha.then_some(&self.checker)
            } else {
                None
            };
            display.paint(&painter, checker);

            if !modal_open && let Some(workspace) = &mut self.edit {
                let space_held = ui.input(|i| i.key_down(Key::Space));
                let allow_primary_drag = !space_held;
                let image_rect = display.view.rect();
                let logical_dims = workspace.session.logical_dimensions();
                match workspace.session.tool {
                    EditTool::Crop => {
                        workspace
                            .crop
                            .sync_bounds(logical_dims, workspace.session.aspect);
                        workspace.crop.show(
                            ui,
                            &painter,
                            &response,
                            CropParams {
                                canvas_rect: rect,
                                image_rect,
                                aspect: workspace.session.aspect,
                                allow_primary_drag,
                            },
                        );
                    }
                    EditTool::Rect | EditTool::Arrow | EditTool::Pixelate => {
                        let style = AnnotationStyle {
                            tool: workspace.session.tool,
                            color: workspace.session.current_color(),
                            thickness_px: workspace.session.stroke_size.stroke_px(logical_dims),
                            pixelate_block_px: workspace
                                .session
                                .stroke_size
                                .pixelate_block(logical_dims),
                        };
                        committed_annotation = workspace.annotation.show(
                            ui,
                            &painter,
                            &response,
                            CanvasGeometry {
                                canvas_rect: rect,
                                image_rect,
                                img_size: logical_dims,
                            },
                            style,
                            allow_primary_drag,
                        );
                    }
                    EditTool::Transform => {}
                }
            }
        } else if !self.loading {
            empty_canvas(&painter, rect.center(), !modal_open && response.hovered());
            if !modal_open {
                if response.hovered() && !response.context_menu_opened() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if response.clicked() {
                    self.act(Action::Open, ui.ctx(), frame);
                }
            }
        }

        if let Some(op) = committed_annotation
            && let Some(workspace) = &mut self.edit
        {
            workspace.session.push(op);
            self.refresh_edit_preview(false);
        }

        let mut menu_action = None;
        let state = self.toolbar_state();
        if !modal_open {
            response.context_menu(|ui| {
                menu_action = toolbar::context_menu(ui, &state, self.config.toolbar);
            });
        }
        if let Some(action) = menu_action {
            self.act(action, ui.ctx(), frame);
        }

        if self.count > 1
            && self.edit.is_none()
            && !modal_open
            && !response.context_menu_opened()
            && !response.dragged_by(PointerButton::Primary)
        {
            let pointer = ui.input(|i| i.pointer.hover_pos());
            let edge_band = 92.0_f32.min(rect.width() * 0.25);
            let arrow_y = rect.center().y - 20.0;
            if pointer.is_some_and(|p| rect.contains(p) && p.x <= rect.left() + edge_band) {
                hovered_edge_nav = true;
                if toolbar::floating_nav_arrow(
                    ui.ctx(),
                    "nav_prev",
                    pos2(rect.left() + 14.0, arrow_y),
                    Icon::Prev,
                ) {
                    self.act(Action::Previous, ui.ctx(), frame);
                }
            }
            if pointer.is_some_and(|p| rect.contains(p) && p.x >= rect.right() - edge_band) {
                hovered_edge_nav = true;
                if toolbar::floating_nav_arrow(
                    ui.ctx(),
                    "nav_next",
                    pos2(rect.right() - 54.0, arrow_y),
                    Icon::Next,
                ) {
                    self.act(Action::Next, ui.ctx(), frame);
                }
            }
        }

        if !self.config.toolbar
            && !modal_open
            && !response.context_menu_opened()
            && !hovered_edge_nav
        {
            let pointer = ui.input(|i| i.pointer.hover_pos());
            let any_down = ui.input(|i| i.pointer.any_down());
            let hover_top =
                !any_down && pointer.is_some_and(|p| rect.contains(p) && p.y <= rect.min.y + 10.0);
            let hover_peek = self
                .toolbar_peek_rect
                .is_some_and(|peek| pointer.is_some_and(|p| peek.expand(6.0).contains(p)));
            if hover_top || hover_peek {
                let (peek_rect, clicked) = toolbar::peek_button(ui.ctx(), rect.min.y);
                self.toolbar_peek_rect = Some(peek_rect);
                if clicked {
                    self.act(Action::Toolbar, ui.ctx(), frame);
                }
            } else {
                self.toolbar_peek_rect = None;
            }
        } else {
            self.toolbar_peek_rect = None;
        }

        if ui.input(|i| !i.raw.hovered_files.is_empty()) {
            painter.rect_filled(rect, 0, Color32::from_black_alpha(180));
            painter.rect_stroke(
                rect.shrink(10.),
                8,
                Stroke::new(2., ACCENT),
                egui::StrokeKind::Inside,
            );
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Suelta la imagen para abrirla",
                FontId::proportional(20.),
                ACCENT,
            );
        }
    }
}

impl eframe::App for FastView {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(windows)]
        if !self.icons_verified
            && crate::windows_assoc::ensure_window_icons(include_bytes!("../assets/icon.ico"))
            && ctx.input(|i| i.viewport().focused == Some(true))
        {
            self.icons_verified = true;
        }
        #[cfg(not(windows))]
        {
            self.icons_verified = true;
        }
        self.receive(&ctx);
        if self.edit.is_none()
            && let Some(anim) = &mut self.animation
        {
            match anim.tick(&ctx) {
                AnimationTick::Frame(frame) => {
                    if let Some(display) = &mut self.displayed {
                        display.texture.set(
                            frame.clone(),
                            TextureOptions {
                                magnification: egui::TextureFilter::Nearest,
                                ..TextureOptions::LINEAR
                            },
                        );
                    }
                }
                AnimationTick::Error(err) => {
                    self.notice = Some(Notice::new(Err(err)));
                    self.animation = None;
                }
                AnimationTick::Idle => {}
            }
        }

        if ctx.input(|i| i.viewport().close_requested()) {
            if self.allow_close_once {
                self.allow_close_once = false;
            } else if self.has_unsaved_edits() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                if self.modal.is_none() {
                    let file_name = self
                        .displayed
                        .as_ref()
                        .map_or_else(|| "imagen".to_owned(), |d| d.image.meta.name.clone());
                    self.modal = Some(ModalDialog::UnsavedChanges {
                        file_name,
                        pending: PendingLeave::CloseWindow,
                    });
                }
            }
        }

        // El primer frame ya conoce el límite real de textura del dispositivo.
        let dropped = ctx.input(|i| {
            i.raw
                .dropped_files
                .first()
                .map(|file| file.path().to_owned())
        });
        if let Some(path) = dropped.or(self.initial_path.take()) {
            let sel = Selection::Open(path);
            if self.has_unsaved_edits() {
                self.request_leave(PendingLeave::Load(sel), &ctx);
            } else {
                self.load(&ctx, sel);
            }
        }

        let modal_open = self.modal.is_some();
        if !modal_open {
            let wants_kb = ctx.egui_wants_keyboard_input();
            let editing = self.edit.is_some();
            let shortcuts = ctx.input(|i| {
                let mut list = Vec::new();
                for action in i
                    .events
                    .iter()
                    .filter_map(Action::shortcut)
                    .filter(|action| action.allowed_for_shortcut(wants_kb, editing))
                {
                    if !list.contains(&action) {
                        list.push(action);
                    }
                }
                list
            });
            for action in shortcuts {
                self.act(action, &ctx, frame);
            }
        }
        if self.config.toolbar {
            let state = self.toolbar_state();
            if let Some(action) = toolbar::show(ui, &state)
                && !modal_open
            {
                self.act(action, &ctx, frame);
            }
        }

        let mut status_action = None;
        let mut editor_cmd = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                self.canvas(ui, frame, modal_open);

                if let Some(workspace) = &mut self.edit {
                    let bar_state = EditorBarState {
                        tool: workspace.session.tool,
                        aspect: workspace.session.aspect,
                        crop_rect: workspace.crop.to_crop_rect(),
                        crop_is_full: workspace.crop.is_full_image(),
                        color_index: workspace.session.color_index,
                        stroke_size: workspace.session.stroke_size,
                        straighten_dark_bg: workspace.session.straighten_dark_bg,
                        can_undo: workspace.session.can_undo(),
                        can_redo: workspace.session.can_redo(),
                        is_dirty: workspace.session.is_dirty(),
                        image_size: workspace.session.logical_dimensions(),
                    };
                    if let Some(cmd) =
                        toolbar::editor_panel(ui, &bar_state, &mut workspace.straighten_deg)
                        && !modal_open
                    {
                        editor_cmd = Some(cmd);
                    }
                }

                let status_info = self.displayed.as_ref().map(|d| {
                    let zoom = d.view.zoom();
                    let is_fit = d.view.is_fit();
                    (&d.image.meta, zoom, is_fit)
                });
                let anim_playing = self
                    .animation
                    .as_ref()
                    .is_some_and(AnimationPlayer::is_playing);
                status_action = status_bar::show(
                    ui,
                    StatusState {
                        image: status_info,
                        position: self.position,
                        count: self.count,
                        loading: self.loading,
                        editing: self.edit.is_some(),
                        anim_playing,
                        notice: self.notice.as_ref(),
                    },
                );
            });

        if let Some(cmd) = editor_cmd {
            self.apply_editor_command(cmd, &ctx, frame);
        }
        if let Some(action) = status_action
            && !modal_open
        {
            self.act(action, &ctx, frame);
        }

        match &self.modal {
            Some(ModalDialog::WindowsAssoc {
                exe_path,
                in_target_dir,
            }) => match toolbar::assoc_modal(&ctx, exe_path, *in_target_dir) {
                Some(AssocDialogChoice::Confirm) => self.confirm_windows_registration(),
                Some(AssocDialogChoice::Cancel) => self.modal = None,
                None => {}
            },
            Some(ModalDialog::OverwriteSave { dest, file_name }) => {
                let dest = dest.clone();
                match toolbar::overwrite_modal(&ctx, file_name) {
                    Some(OverwriteChoice::Overwrite) => {
                        self.modal = None;
                        self.save_edited_to(dest, &ctx, None);
                    }
                    Some(OverwriteChoice::SaveAs) => {
                        self.modal = None;
                        let _ = self.run_save_as(&ctx, frame, None);
                    }
                    Some(OverwriteChoice::Cancel) => self.modal = None,
                    None => {}
                }
            }
            Some(ModalDialog::UnsavedChanges { file_name, pending }) => {
                let pending = pending.clone();
                match toolbar::unsaved_modal(&ctx, file_name) {
                    Some(UnsavedChoice::Save) => {
                        self.modal = None;
                        let current_path =
                            self.displayed.as_ref().map(|d| d.image.meta.path.clone());
                        if let Some(path) = current_path {
                            if SaveFormat::from_path(&path).is_some() {
                                self.save_edited_to(path, &ctx, Some(pending));
                            } else {
                                let _ = self.run_save_as(&ctx, frame, Some(pending));
                            }
                        }
                    }
                    Some(UnsavedChoice::Discard) => {
                        self.modal = None;
                        self.execute_pending_leave(pending, &ctx);
                    }
                    Some(UnsavedChoice::KeepEditing) => self.modal = None,
                    None => {}
                }
            }
            Some(ModalDialog::MoveToTrash {
                path,
                file_name,
                has_unsaved_edits,
            }) => {
                let path = path.clone();
                let file_name = file_name.clone();
                match toolbar::trash_modal(&ctx, &file_name, *has_unsaved_edits) {
                    Some(TrashChoice::Confirm) => {
                        self.modal = None;
                        self.confirm_move_to_trash(path, &file_name, &ctx);
                    }
                    Some(TrashChoice::Cancel) => self.modal = None,
                    None => {}
                }
            }
            None => {}
        }
    }
}

impl Displayed {
    fn apply(&mut self, action: Action, ctx: &Context) -> Option<Result<&'static str, String>> {
        let path = &self.image.meta.path;
        match action {
            Action::Fit => self.view.fit(),
            Action::ActualSize => self.view.actual_size(),
            Action::ZoomTo(factor) => self.view.set_zoom(factor),
            Action::RotateLeft | Action::RotateRight => {
                self.view.rotate(action == Action::RotateRight)
            }
            Action::ZoomIn | Action::ZoomOut => {
                let factor = if action == Action::ZoomIn { 1.25 } else { 0.8 };
                self.view
                    .zoom_at(factor, ctx.input(|i| i.pointer.hover_pos()));
            }
            Action::CopyImage => {
                return Some(
                    actions::copy_image(&self.image.pixels, self.view.turns())
                        .map(|()| "Imagen copiada")
                        .map_err(|e| format!("No se pudo copiar la imagen · {e}")),
                );
            }
            Action::CopyPath => {
                return Some(
                    actions::copy_path(path)
                        .map(|()| "Ruta copiada")
                        .map_err(|e| format!("No se pudo copiar la ruta · {e}")),
                );
            }
            Action::ShowInFolder => {
                return Some(
                    actions::show_in_folder(path)
                        .map(|()| "Ubicación abierta")
                        .map_err(|e| format!("No se pudo abrir el Explorador · {e}")),
                );
            }
            _ => {}
        }
        None
    }

    fn paint(&self, painter: &Painter, checker: Option<&TextureHandle>) {
        let rect = self.view.rect();
        if let Some(grid) = checker {
            let uv = Rect::from_min_size(Pos2::ZERO, rect.size() / 24.);
            painter.image(grid.id(), rect, uv, Color32::WHITE);
        }
        let mut mesh = egui::Mesh::with_texture(self.texture.id());
        mesh.add_rect_with_uv(
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color32::WHITE,
        );
        // Girar las coordenadas de textura evita rotar o subir los píxeles en cada giro.
        for vertex in &mut mesh.vertices {
            for _ in 0..self.view.turns() {
                vertex.uv = pos2(vertex.uv.y, 1. - vertex.uv.x);
            }
        }
        painter.add(mesh);
    }
}

fn empty_canvas(painter: &Painter, center: Pos2, hovered: bool) {
    let icon = center - vec2(0., 38.);
    let stroke = Stroke::new(2., ACCENT);
    painter.rect_stroke(
        Rect::from_center_size(icon, vec2(48., 38.)),
        6,
        stroke,
        egui::StrokeKind::Inside,
    );
    painter.circle_filled(icon + vec2(10., -7.), 3.5, ACCENT);
    painter.line(
        vec![
            icon + vec2(-22., 10.),
            icon + vec2(-7., -4.),
            icon + vec2(4., 6.),
            icon + vec2(11., 0.),
            icon + vec2(22., 10.),
        ],
        stroke,
    );
    painter.text(
        center + vec2(0., 12.),
        Align2::CENTER_CENTER,
        "Arrastra una imagen o haz clic para abrir",
        FontId::proportional(18.),
        if hovered {
            ACCENT
        } else {
            Color32::from_gray(224)
        },
    );
    painter.text(
        center + vec2(0., 41.),
        Align2::CENTER_CENTER,
        "PNG   ·   JPEG   ·   GIF   ·   WebP   ·   BMP",
        FontId::proportional(13.),
        Color32::from_gray(150),
    );
}
