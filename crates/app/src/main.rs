//! RofLoxBox: a DJ application for rekordbox USB exports.

// Release builds on Windows open no console window next to the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// The name shown to users.
pub const APP_NAME: &str = "RofLoxBox";
/// 0.<number of commits>.0 (see build.rs).
pub const VERSION: &str = env!("ROFLOXBOX_VERSION");

mod gui;
mod analyze;
mod app;
mod artwork;
mod browser;
mod config;
mod convert;
mod controller;
mod cue_template;
mod deck;
mod example_track;
mod frame_times;
mod effects;
mod lang;
mod layout;
mod library;
mod os_drop;
mod panes;
mod parts;
mod own_skins;
mod presets;
mod whats_new;
mod prefs_view;
mod preview;
mod rekordbox_db;
mod rekordbox_save;
mod screen_layout;
mod sections;
mod skin;
mod stems;
mod stick_edits;
mod tour;
mod update;
mod usb_export;
mod usb_import;
mod waveform;
mod waveform_look;
mod widgets;

/// The app icon for the window, taskbar and Dock (packaging/icon.svg).
fn window_icon() -> crate::gui::IconData {
    let png = include_bytes!("../../../packaging/icons/RofLoxBox-256.png");
    eframe::icon_data::from_png_bytes(png).unwrap_or_default()
}

/// The engine drawing the window in this run.
pub static DRAW_ENGINE: std::sync::OnceLock<config::DrawEngine> = std::sync::OnceLock::new();

/// Where a start with a chosen engine is noted until the window opens: still
/// there at the next start, that engine didn't open it.
fn engine_trial() -> std::path::PathBuf {
    config::data_dir().join("draw-engine-trial")
}

/// The drawing engine for this run: `ROFLOXBOX_RENDERER`, else Settings'
/// choice. Automatic is Metal on a Mac (OpenGL there is translated to Metal
/// on the processor) and OpenGL elsewhere. A chosen engine that didn't open
/// the window last time is given up for Automatic.
fn draw_options() -> eframe::NativeOptions {
    use config::DrawEngine;
    let mut engine = std::env::var("ROFLOXBOX_RENDERER")
        .ok()
        .and_then(|name| DrawEngine::parse(&name))
        .unwrap_or_else(|| config::Config::load().prefs.draw_engine);
    if std::fs::remove_file(engine_trial()).is_ok() {
        eprintln!("The drawing engine {} didn't open the window: back to Automatic", engine.name());
        let mut config = config::Config::load();
        config.prefs.draw_engine = DrawEngine::Automatic;
        config.save();
        engine = DrawEngine::Automatic;
    }
    if engine != DrawEngine::Automatic {
        let _ = std::fs::write(engine_trial(), &*engine.name());
    }
    let _ = DRAW_ENGINE.set(engine);
    let backends = match engine.resolved() {
        DrawEngine::OpenGl | DrawEngine::Automatic => {
            return eframe::NativeOptions {
                renderer: eframe::Renderer::Glow,
                ..Default::default()
            };
        }
        DrawEngine::Vulkan => eframe::wgpu::Backends::VULKAN,
        DrawEngine::DirectX12 => eframe::wgpu::Backends::DX12,
        DrawEngine::Metal => eframe::wgpu::Backends::METAL,
    };
    let mut options =
        eframe::NativeOptions { renderer: eframe::Renderer::Wgpu, ..Default::default() };
    options.wgpu_options.wgpu_setup =
        eframe::egui_wgpu::WgpuSetup::CreateNew(eframe::egui_wgpu::WgpuSetupCreateNew {
            instance_descriptor: eframe::wgpu::InstanceDescriptor {
                backends,
                ..eframe::wgpu::InstanceDescriptor::from_env_or_default()
            },
            ..Default::default()
        });
    options
}

/// The window opened: the engine chosen works.
pub fn draw_engine_started() {
    let _ = std::fs::remove_file(engine_trial());
}

fn main() -> eframe::Result {
    let mut viewport = crate::gui::ViewportBuilder::default()
        .with_inner_size([1440.0, 920.0])
        .with_title(format!("{APP_NAME} {VERSION}"))
        .with_icon(window_icon());
    // Test aid: start in full screen.
    if std::env::var_os("ROFLOXBOX_FULLSCREEN").is_some() {
        viewport = viewport.with_fullscreen(true);
    }
    // Test aid: open the window at "x,y" (for example on another monitor).
    if let Some((x, y)) = std::env::var("ROFLOXBOX_WINDOW_POS")
        .ok()
        .and_then(|p| {
            p.split_once(',').map(|(x, y)| (x.trim().parse::<f32>(), y.trim().parse::<f32>()))
        })
        .and_then(|(x, y)| Some((x.ok()?, y.ok()?)))
    {
        viewport = viewport.with_position([x, y]);
    }
    let options = eframe::NativeOptions { viewport, ..draw_options() };
    eframe::run_native(APP_NAME, options, Box::new(|cc| Ok(Box::new(app::RofLoxBoxApp::new(cc)))))
}
