//! Uses the window the way a mouse and a keyboard do.

use iced::{Event, Point, Settings, Size, Vector, mouse};
use iced_test::Simulator;
use trove_rig_editor::app::{App, Field, Message, Tab, Then, Tool};
use trove_rig_editor::keys::Channel;
use trove_rig_editor::look;
use trove_rig_editor::timeline::Key;

fn act(app: &mut App, does: impl FnOnce(&mut Simulator<'_, Message>)) {
    let settings = Settings {
        default_font: look::FONT,
        ..Settings::default()
    };
    let mut window = Simulator::with_size(settings, app.size, app.view());
    does(&mut window);
    let messages: Vec<_> = window.into_messages().collect();
    for message in messages {
        let _ = app.update(message);
    }
}

fn click(app: &mut App, label: &str) {
    act(app, |window| {
        window.click(label).expect(label);
    });
}

fn drag(app: &mut App, from: Point, by: Vector) {
    act(app, |window| {
        let to = |at: Point| Event::Mouse(mouse::Event::CursorMoved { position: at });
        window.point_at(from);
        window.simulate([
            to(from),
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        ]);
        for part in [0.5, 1.0] {
            let at = from + by * part;
            window.point_at(at);
            window.simulate([to(at)]);
        }
        window.simulate([Event::Mouse(mouse::Event::ButtonReleased(
            mouse::Button::Left,
        ))]);
    });
}

/// Where the view starts, and how big it is without the timeline.
fn view_place(app: &App) -> (Vector, [f32; 2]) {
    let size = app.size;
    (
        Vector::new(8.0 + 260.0 + 8.0 + 1.0, 48.0 + 36.0 + 1.0),
        [size.width - 594.0, size.height - 48.0 - 32.0 - 38.0],
    )
}

#[test]
fn builds_and_animates_a_rig() {
    let mut app = App::default();
    app.size = Size::new(1180.0, 720.0);
    let _ = app.update(Message::AddBone);
    let _ = app.update(Message::Frame);
    assert_eq!(app.bone, Some(1));

    let (start, size) = view_place(&app);
    let screen = app.orbit.view(size);
    let on_screen = |place: [f32; 3]| {
        let [x, y, _] = screen.to_window(size, place);
        Point::new(x, size[1] - y) + start
    };
    let before = app.world[1].position;
    let middle = on_screen(before);
    let arrow = on_screen([before[0] + 0.1, before[1], before[2]]) - middle;
    let along = arrow * (50.0 / (arrow.x.powi(2) + arrow.y.powi(2)).sqrt());
    drag(&mut app, middle + along, along);
    let after = app.world[1].position;
    assert!(after[0] > before[0] + 0.01, "{before:?} {after:?}");
    assert!((after[1] - before[1]).abs() < 1e-4 && (after[2] - before[2]).abs() < 1e-4);
    // One drag is one step back.
    let _ = app.update(Message::Undo);
    assert_eq!(app.world[1].position, before);
    let _ = app.update(Message::Redo);
    assert_eq!(app.world[1].position, after);

    let _ = app.update(Message::Tool(Tool::Turn));
    let _ = app.update(Message::DragStarted);
    let _ = app.update(Message::TurnBone([0.0, 0.0, 1.0], 0.5));
    let _ = app.update(Message::TurnBone([0.0, 0.0, 1.0], 1.0));
    let _ = app.update(Message::DragEnded);
    let side = app.world[1].apply_to_vector(&[1.0, 0.0, 0.0]);
    assert!((side[1].atan2(side[0]) - 1.0).abs() < 1e-4, "{side:?}");

    click(&mut app, "Animate");
    assert_eq!(app.tab, Tab::Animate);
    click(&mut app, "New animation");
    assert!(app.clip.is_some());
    let _ = app.update(Message::SetKey);
    let _ = app.update(Message::Step(10));
    let _ = app.update(Message::DragStarted);
    let _ = app.update(Message::MoveBone([0.0, 1.0, 0.0]));
    let _ = app.update(Message::DragEnded);
    let time = app.time;
    let there = app.world[1].position;
    assert!((there[1] - after[1] - 1.0).abs() < 1e-4);
    let _ = app.update(Message::Seek(time * 0.5));
    let half = app.world[1].position[1];
    assert!(half > after[1] + 0.3 && half < there[1] - 0.3, "{half}");

    let channel = Channel::Position;
    let _ = app.update(Message::ChooseKeys(vec![Key { channel, time }]));
    for (begins, by) in [(true, 1.0), (false, 5.0)] {
        let time = by * app.step();
        let _ = app.update(Message::DragKeys {
            begins,
            time,
            value: None,
        });
    }
    let _ = app.update(Message::DragEnded);
    let _ = app.update(Message::Seek(time + 5.0 * app.step()));
    let moved = app.world[1].position;
    assert!((moved[1] - there[1]).abs() < 1e-3, "{moved:?} {there:?}");
    let _ = app.update(Message::RemoveKeys);
    assert!((app.world[1].position[1] - after[1]).abs() < 1e-3);
}

#[test]
fn asks_before_changes_are_lost() {
    let mut app = App::default();
    let _ = app.update(Message::New);
    assert!(app.ask.is_none());
    let _ = app.update(Message::AddBone);
    click(&mut app, "New");
    assert!(app.ask.is_some());
    click(&mut app, "Cancel");
    assert_eq!(app.ends.len(), 2);
    click(&mut app, "New");
    click(&mut app, "Don't save");
    assert!(app.ask.is_none());
    assert_eq!(app.ends.len(), 1);
}

#[test]
fn saves_and_opens_again() {
    let folder = std::env::temp_dir().join(format!("trove-rig-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let path = folder.join("own.gr2");
    let mut app = App::default();
    let _ = app.update(Message::AddBone);
    let _ = app.update(Message::Type(Field::BoneName, "tail".to_string()));
    let _ = app.update(Message::AddClip);
    let _ = app.update(Message::SaveTo(0, Some(path.clone()), Then::Nothing));
    assert!(!app.project.has_changes(), "{:?}", app.notice);

    let mut app = App::default();
    app.open(vec![path.clone()]);
    assert_eq!(app.ends.len(), 2);
    let skeleton = app.project.skeleton(app.rig).expect("a rig");
    assert_eq!(skeleton.bones[1].name, "tail");
    assert_eq!(app.project.clips().len(), 1);
    let _ = app.update(Message::ChooseBone(Some(1)));
    let _ = app.update(Message::RemoveBone);
    let _ = app.update(Message::Save);
    let mut app = App::default();
    app.open(vec![path]);
    assert_eq!(app.ends.len(), 1);
    std::fs::remove_dir_all(&folder).expect("to clean up");
}
