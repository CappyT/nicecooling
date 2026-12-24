//! A window with client-side decorations: the shadow is a part of the viewport, not of the app.

mod support;

use gpui::{Corners, Decorations, Edges, TestAppContext, Tiling, px};
use nicecooling::dashboards::{Kind, TextKind, Tile};
use nicecooling::graphs::view::{GraphRow, RowState, shared_view};
use nicecooling::screens::ui::shell_corners;
use nicecooling::shell::Page;
use nicecooling_graph::eval::EndValue;
use nicecooling_graph::model::{Connection, Graph, Kind as NodeKind, Node, StoredGraph};
use support::dashboards::{Desk, WATER, board, live, open, text, tile, values};

const SHADOW: f32 = 20.;

/// The shadow of a window that floats, that is tiled at the right side, that fills the left
/// half of the screen, and that is maximized.
fn frames() -> [(&'static str, Edges<f32>); 4] {
    let all = Edges::all(SHADOW);
    [
        ("floating", all),
        ("right side tiled", Edges { right: 0., ..all }),
        (
            "left half",
            Edges {
                right: SHADOW,
                ..Edges::default()
            },
        ),
        ("maximized", Edges::default()),
    ]
}

fn near(a: gpui::Pixels, b: gpui::Pixels) -> bool {
    // GPUI moves an edge to a whole device pixel.
    f32::from(a - b).abs() < 0.6
}

fn edit(desk: &mut Desk) {
    desk.click("dashboard-edit");
}

#[gpui::test]
fn column_12_ends_at_the_right_edge_of_the_grid(cx: &mut TestAppContext) {
    let tiles = values(&[(0, 0), (9, 0), (9, 1)]);
    let mut desk = open(cx, &live(), vec![board("Main loop", tiles)]);
    for in_edit in [false, true] {
        if in_edit {
            edit(&mut desk);
        }
        for width in [1100., 1700.] {
            for (name, shadow) in frames() {
                // One frame after the change.
                desk.reframe(width, 700., shadow);
                let (frame, grid) = (desk.at("window-frame"), desk.at("dashboard-grid"));
                let text = format!("{width} {name}, edit: {in_edit}");
                assert!(near(grid.right(), frame.right() - gpui::px(24.)), "{text}");
                assert!(near(desk.at("tile-0-0").left(), grid.left()), "{text}");
                for tile in ["tile-9-0", "tile-9-1"] {
                    let right = desk.at(tile).right();
                    assert!(near(right, grid.right()), "{text}: {right} of {grid:?}");
                }
            }
        }
    }
}

/// The distance in px between the left edges of two columns.
fn pitch(desk: &mut Desk) -> f32 {
    (f32::from(desk.at("dashboard-grid").size.width) + 12.) / 12.
}

#[gpui::test]
fn drag_and_resize_count_the_columns_that_show(cx: &mut TestAppContext) {
    for (name, shadow) in frames() {
        let mut desk = open(cx, &live(), vec![board("Main loop", values(&[(0, 0)]))]);
        desk.reframe(1700., 700., shadow);
        edit(&mut desk);
        // 8.55 columns are 9 columns to the nearest cell. In a grid that is 42 px too wide
        // they are 8.3.
        let from = desk.at("tile-0-0");
        let dx = 8.55 * pitch(&mut desk);
        desk.drag("tile-0-0", dx, 0.);
        let (target, grid) = (desk.at("drag-target"), desk.at("dashboard-grid"));
        assert!(near(target.right(), grid.right()), "{name}: {target:?}");
        desk.release(from, dx, 0.);
        assert_eq!(desk.places(), [(9, 0)], "{name}");

        let mut desk = open(cx, &live(), vec![board("Main loop", values(&[(0, 0)]))]);
        desk.reframe(1700., 700., shadow);
        edit(&mut desk);
        let from = desk.at("tile-handle");
        let dx = 8.55 * pitch(&mut desk);
        desk.drag("tile-handle", dx, 0.);
        desk.release(from, dx, 0.);
        assert_eq!(desk.boards()[0].tiles[0].col_span, 12, "{name}");
    }
}

#[gpui::test]
fn selected_tile_scrolls_into_the_part_of_the_window_that_shows(cx: &mut TestAppContext) {
    let tiles = values(&(0..8).map(|n| (0, n * 2)).collect::<Vec<_>>());
    let mut desk = open(cx, &live(), vec![board("Main loop", tiles)]);
    for (name, shadow) in frames() {
        desk.reframe(1100., 700., shadow);
        desk.focus_grid();
        desk.keys("right down down down down down down down");
        assert_eq!(desk.selected(), Some(7), "{name}");
        assert!(desk.is_inside("tile-0-14", "screen-scroll", 0.6), "{name}");
        assert!(
            desk.is_inside("screen-scroll", "window-frame", 0.6),
            "{name}"
        );
        desk.view(|view, _| view.dashboards_ui().selected = None);
        desk.keys("shift-tab");
    }
}

#[gpui::test]
fn tabs_end_before_the_buttons(cx: &mut TestAppContext) {
    // Names of many lengths: with some of them one more tab nearly fits.
    for length in 1..24 {
        let name = "a".repeat(length);
        let boards = (0..16).map(|_| board(&name, vec![])).collect();
        let mut desk = open(cx, &live(), boards);
        for (frame, shadow) in frames() {
            desk.reframe(1100., 700., shadow);
            let last = desk.find("tab-more").or_else(|| desk.find("tab-15"));
            let right = last.expect("the last tab").right();
            let new = desk.at("dashboard-new").left();
            let text = format!("{length} characters, {frame}");
            assert!(right <= new, "{text}: {right} is over {new}");
            assert!(desk.is_inside("tab-strip", "window-frame", 0.6), "{text}");
        }
    }
}

#[gpui::test]
fn dialog_is_in_the_centre_of_the_window_that_shows(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), vec![board("Main loop", values(&[(0, 0)]))]);
    edit(&mut desk);
    let tiles = desk.boards()[0].tiles.clone();
    for dialog in ["modal-dialog", "tile-settings"] {
        desk.view(|view, _| {
            let ui = view.dashboards_ui();
            ui.close_dialog();
            if dialog == "modal-dialog" {
                ui.delete_open = true;
            } else {
                ui.settings = Some(nicecooling::screens::dashboards::TileDraft::of(
                    &tiles[0], 0,
                ));
            }
        });
        for width in [1100., 1700.] {
            for (name, shadow) in frames() {
                desk.reframe(width, 700., shadow);
                let text = format!("{dialog}, {width} {name}");
                let (frame, scrim) = (desk.at("window-frame"), desk.at("modal-scrim"));
                assert!(near(scrim.left(), frame.left()), "{text}: {scrim:?}");
                assert!(near(scrim.top(), frame.top()), "{text}: {scrim:?}");
                assert!(near(scrim.right(), frame.right()), "{text}: {scrim:?}");
                assert!(near(scrim.bottom(), frame.bottom()), "{text}: {scrim:?}");
                let shown = desk.at(dialog);
                assert!(near(shown.center().x, frame.center().x), "{text}");
                assert!(near(shown.top(), frame.top() + gpui::px(120.)), "{text}");
            }
        }
    }
}

/// The Graph editor in the window, on a Graph with one connection.
fn open_editor(cx: &mut TestAppContext) -> Desk {
    let mut graph = Graph::new("graph_1", "Delta T");
    graph.nodes = vec![
        Node::new(1, NodeKind::Constant).with_param("value", 1),
        Node::new(2, NodeKind::SensorEnd),
    ];
    graph.connections = vec![Connection::new(1, 2, "a")];
    let shared = shared_view();
    shared.lock().expect("the view").rows = vec![GraphRow {
        id: graph.id.clone(),
        name: graph.name.clone(),
        enabled: true,
        state: RowState::Running,
        values: Default::default(),
        end: EndValue::None,
        stored: StoredGraph::Valid(graph.clone()),
        run: None,
    }];
    let mut desk = open(cx, &live(), vec![]);
    desk.view(|view, _| view.graphs_ui().editor = Some(graph));
    desk.app(|app| {
        app.graph_view = Some(shared);
        app.page = Page::Graphs;
    });
    desk
}

/// `graph-editor.md`: the node list is a column from a window width of 1280 px. The width of a
/// window is what the user sees of it, without the shadow and with the border.
#[gpui::test]
fn graph_editor_takes_the_width_of_the_window_that_shows(cx: &mut TestAppContext) {
    let mut desk = open_editor(cx);
    for (name, shadow) in frames() {
        let shadows = shadow.left + shadow.right;
        for (shown, column) in [(1280., true), (1279., false), (1700., true), (1100., false)] {
            desk.reframe(shown + shadows, 800., shadow);
            let has_column = desk.find("graph-node-column").is_some();
            assert_eq!(has_column, column, "{shown} px, {name}");
            assert!(
                desk.is_inside("graph-editor", "window-frame", 0.6),
                "{name}"
            );
        }
    }
}

#[gpui::test]
fn every_tile_keeps_its_number_in_a_narrow_frame(cx: &mut TestAppContext) {
    let tiles: Vec<Tile> = vec![
        tile(Kind::Value, WATER, (0, 0), (2, 1)),
        tile(Kind::Gauge, WATER, (10, 0), (2, 2)),
        text(TextKind::Note, "PC 2", (11, 2), (1, 1)),
    ];
    let mut desk = open(cx, &live(), vec![board("Main loop", tiles)]);
    for (name, shadow) in frames() {
        desk.reframe(1100., 700., shadow);
        for tile in ["tile-0-0", "tile-10-0"] {
            assert!(
                desk.is_inside(&format!("{tile}-value"), tile, 0.6),
                "{name}"
            );
        }
        assert!(desk.is_inside("tile-11-2-text", "tile-11-2", 0.6), "{name}");
    }
}

/// The corners of the app inside a window that is tiled at these edges.
fn corners(top: bool, right: bool, bottom: bool, left: bool) -> [f32; 4] {
    let tiling = Tiling {
        top,
        right,
        bottom,
        left,
    };
    let corners = shell_corners(Decorations::Client { tiling });
    [
        corners.top_left,
        corners.top_right,
        corners.bottom_right,
        corners.bottom_left,
    ]
    .map(f32::from)
}

#[test]
fn a_corner_is_square_next_to_a_tiled_edge() {
    let (on, off) = (true, false);
    assert_eq!(corners(off, off, off, off), [14.; 4], "floating");
    assert_eq!(corners(on, off, off, off), [0., 0., 14., 14.], "top");
    assert_eq!(corners(off, on, off, off), [14., 0., 0., 14.], "right");
    assert_eq!(corners(off, off, on, off), [14., 14., 0., 0.], "bottom");
    assert_eq!(corners(off, off, off, on), [0., 14., 14., 0.], "left");
    assert_eq!(corners(on, off, on, on), [0.; 4], "left half");
    assert_eq!(corners(on, off, off, on), [0., 0., 14., 0.], "a quarter");
    // GPUI gives a maximized and a fullscreen window as tiled at each edge.
    assert_eq!(corners(on, on, on, on), [0.; 4], "maximized");
    assert_eq!(shell_corners(Decorations::Server), Corners::default());
}

/// The frame of gpui-component takes its radius from the theme. The app is inside its border
/// of 1 px.
#[gpui::test]
fn frame_has_the_radius_of_libadwaita_in_both_themes(cx: &mut TestAppContext) {
    let mut desk = open(cx, &live(), vec![]);
    for mode in [
        gpui_component::ThemeMode::Light,
        gpui_component::ThemeMode::Dark,
    ] {
        let radius = desk.visual.update(|window, cx| {
            gpui_component::Theme::change(mode, Some(window), cx);
            gpui_component::Theme::global(cx).window_radius
        });
        assert_eq!(radius, px(15.), "{mode:?}");
    }
    assert_eq!(corners(false, false, false, false)[0], 15. - 1.);
}
