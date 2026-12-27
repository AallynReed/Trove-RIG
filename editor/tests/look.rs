//! Pictures of the whole window, to look at. `RIG_FILES` names what to open, `RIG_PICTURES` where the pictures go.

use std::path::{Path, PathBuf};

use iced::{Settings, Size};
use iced_test::Simulator;
use trove_rig_editor::app::{App, Message, Part, Tab, Tool};
use trove_rig_editor::look;
use trove_rig_editor::timeline::Kind;

fn take(app: &App, folder: &Path, name: &str) {
    let settings = Settings {
        default_font: look::FONT,
        ..Settings::default()
    };
    let mut window = Simulator::with_size(settings, app.size, app.view());
    let picture = window.snapshot(&app.theme()).expect("a picture");
    let path = folder.join(name);
    assert!(picture.matches_image(&path).expect("a file"), "{name}");
}

#[test]
#[ignore = "writes pictures"]
fn takes_pictures() {
    let folder = PathBuf::from(std::env::var_os("RIG_PICTURES").expect("RIG_PICTURES"));
    let files = std::env::var_os("RIG_FILES").expect("RIG_FILES");
    for (width, height) in [(820.0, 520.0), (1180.0, 720.0), (1920.0, 1040.0)] {
        for light in [false, true] {
            let mut app = App::default();
            app.open(std::env::split_paths(&files).collect());
            app.set_light(light);
            app.size = Size::new(width, height);
            let mode = if light { "light" } else { "dark" };
            let take = |app: &App, name: &str| {
                take(app, &folder, &format!("{name}-{width}-{mode}.png"));
            };
            for (tab, name) in [(Tab::Rig, "rig"), (Tab::Animate, "animate")] {
                let _ = app.update(Message::Go(tab));
                let count = app.ends.len();
                let wanted = std::env::var("RIG_BONE").ok();
                let bone = wanted.map_or(count / 3, |bone| bone.parse().expect("a number"));
                let _ = app.update(Message::ChooseBone(Some(bone)));
                let _ = app.update(Message::Seek(0.3));
                std::thread::sleep(std::time::Duration::from_millis(300));
                app.now = std::time::Instant::now();
                take(&app, name);
            }
            let _ = app.update(Message::Kind(Kind::Curves));
            let _ = app.update(Message::Tool(Tool::Turn));
            let _ = app.update(Message::Show(Part::Names));
            take(&app, "curves");
            if width < 1000.0 {
                let _ = app.update(Message::SetKey);
                let _ = app.update(Message::CloseRequested);
                take(&app, "question");
            }
        }
    }
}
