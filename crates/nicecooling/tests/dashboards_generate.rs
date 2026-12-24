mod support;

use nicecooling::dashboards::generate::{empty_name, generate};
use nicecooling::dashboards::grid::check;
use nicecooling::dashboards::{Dashboard, Kind, Tile};
use nicecooling::model::{ChannelInfo, Control, CurveSpec, DerivedDef, LoopInfo, Snapshot};
use support::fixtures::{LEAKSHIELD, full, sensor};

const WATER: &str = "nct6798_temp1";

fn make(snapshot: &Snapshot) -> Dashboard {
    generate(&snapshot.loops[0], snapshot, &[])
}

/// Channels with a speed sensor and a Curve on the water temperature: `fan_00`, `fan_01`, ...
fn add_fans(snapshot: &mut Snapshot, count: usize) {
    for n in 0..count {
        let (id, speed) = (format!("fan_{n:02}"), format!("speed_{n:02}"));
        let info = sensor(&speed, &speed, "fan", "rpm", "hwmon", "nct6798");
        snapshot.sensors.insert(speed.clone(), info);
        let channel = ChannelInfo {
            id: id.clone(),
            name: format!("Fan {n}"),
            control: Control::Curve,
            curve: CurveSpec {
                input: Some(WATER.to_owned()),
                ..Default::default()
            },
            fan_sensor: Some(speed),
            ..Default::default()
        };
        snapshot.channels.insert(id, channel);
    }
}

fn with_fans(count: usize) -> Snapshot {
    let mut snapshot = full().snapshot;
    add_fans(&mut snapshot, count);
    snapshot
}

/// The Input of the Curve of a fan.
fn set_input(snapshot: &mut Snapshot, fan: &str, input: &str) {
    let channel = snapshot.channels.get_mut(fan).expect("the fan");
    channel.curve.input = Some(input.to_owned());
}

fn find<'a>(dashboard: &'a Dashboard, sensor: &str) -> &'a Tile {
    dashboard
        .tiles
        .iter()
        .find(|tile| tile.sensor == sensor)
        .unwrap_or_else(|| panic!("no Tile on {sensor}"))
}

fn place(dashboard: &Dashboard, sensor: &str) -> (usize, usize, usize, usize) {
    let tile = find(dashboard, sensor);
    (tile.col, tile.row, tile.col_span, tile.row_span)
}

/// The speed sensors of the fan Tiles, in reading order.
fn fans(dashboard: &Dashboard) -> Vec<&str> {
    dashboard
        .tiles
        .iter()
        .map(|tile| tile.sensor.as_str())
        .filter(|id| id.starts_with("speed_"))
        .collect()
}

fn pressure() -> String {
    format!("{LEAKSHIELD}_pressure")
}

fn fill_level() -> String {
    format!("{LEAKSHIELD}_fill_level")
}

#[test]
fn loop_with_every_part_gives_5_tiles() {
    let dashboard = make(&full().snapshot);
    assert_eq!(dashboard.name, "Main loop");
    assert_eq!(dashboard.tiles.len(), 5);
    let kind = |sensor: &str| find(&dashboard, sensor).kind;
    assert_eq!(kind(&pressure()), Kind::Gauge);
    assert_eq!(kind(&fill_level()), Kind::Bar);
    assert_eq!(kind("loop_1_flow"), Kind::Value);
    assert_eq!(kind(WATER), Kind::Chart);
    assert_eq!(kind("nct6798_fan6"), Kind::Value);
    let gauge = find(&dashboard, &pressure());
    assert_eq!((gauge.min, gauge.max), (0.0, 450.0));
    let bar = find(&dashboard, &fill_level());
    assert_eq!((bar.min, bar.max), (0.0, 100.0));
    assert_eq!(find(&dashboard, WATER).span_min, 60);
}

#[test]
fn places_of_the_5_tiles_and_2_fans() {
    let dashboard = make(&with_fans(2));
    assert_eq!(place(&dashboard, &pressure()), (0, 0, 3, 3));
    assert_eq!(place(&dashboard, &fill_level()), (3, 0, 3, 1));
    assert_eq!(place(&dashboard, "loop_1_flow"), (6, 0, 3, 1));
    assert_eq!(place(&dashboard, WATER), (3, 1, 6, 2));
    assert_eq!(place(&dashboard, "nct6798_fan6"), (9, 0, 3, 1));
    assert_eq!(place(&dashboard, "speed_00"), (9, 1, 3, 1));
    assert_eq!(place(&dashboard, "speed_01"), (9, 2, 3, 1));
}

#[test]
fn five_fans_use_row_3() {
    let dashboard = make(&with_fans(5));
    assert_eq!(place(&dashboard, "speed_02"), (0, 3, 3, 1));
    assert_eq!(place(&dashboard, "speed_03"), (3, 3, 3, 1));
    assert_eq!(place(&dashboard, "speed_04"), (6, 3, 3, 1));
}

#[test]
fn ten_fans_give_8_fan_tiles() {
    let mut snapshot = with_fans(10);
    // A fan without a speed sensor takes none of the 8 places.
    snapshot.channels.get_mut("fan_00").expect("fan").fan_sensor = None;
    let dashboard = make(&snapshot);
    let expected: Vec<String> = (1..9).map(|n| format!("speed_{n:02}")).collect();
    assert_eq!(fans(&dashboard), expected);
}

#[test]
fn loop_without_a_leakshield_has_no_pressure_and_no_fill_level() {
    let mut snapshot = full().snapshot;
    snapshot.loops[0].leakshield = None;
    let dashboard = make(&snapshot);
    let sensors: Vec<&str> = dashboard.tiles.iter().map(|t| t.sensor.as_str()).collect();
    assert_eq!(sensors, ["loop_1_flow", WATER, "nct6798_fan6"]);
}

#[test]
fn places_without_a_leakshield() {
    let mut snapshot = full().snapshot;
    snapshot.loops[0].leakshield = None;
    let dashboard = make(&snapshot);
    assert_eq!(place(&dashboard, "loop_1_flow"), (0, 0, 3, 1));
    assert_eq!(place(&dashboard, WATER), (3, 0, 6, 2));
    assert_eq!(place(&dashboard, "nct6798_fan6"), (9, 0, 3, 1));
}

#[test]
fn loop_with_no_sensor_gives_a_dashboard_with_no_tile() {
    let snapshot = Snapshot {
        loops: vec![LoopInfo {
            id: "loop_2".into(),
            name: "GPU loop".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let dashboard = make(&snapshot);
    assert_eq!(
        (dashboard.name.as_str(), dashboard.tiles.len()),
        ("GPU loop", 0)
    );
}

#[test]
fn pump_without_a_speed_sensor_gives_no_tile() {
    let mut snapshot = full().snapshot;
    let pump = snapshot.channels.get_mut("nct6798_pwm6").expect("pump");
    pump.fan_sensor = None;
    assert_eq!(make(&snapshot).tiles.len(), 4);
}

/// A second Loop with a pump of its own.
fn with_gpu_loop() -> Snapshot {
    let mut snapshot = with_fans(1);
    let speed = sensor(
        "speed_pump2",
        "Pump 2 speed",
        "fan",
        "rpm",
        "hwmon",
        "nct6798",
    );
    snapshot.sensors.insert(speed.id.clone(), speed);
    let pump = ChannelInfo {
        id: "pump_2".into(),
        name: "Pump 2".into(),
        is_pump: true,
        fan_sensor: Some("speed_pump2".into()),
        ..Default::default()
    };
    snapshot.channels.insert(pump.id.clone(), pump);
    snapshot.loops.push(LoopInfo {
        id: "loop_2".into(),
        name: "GPU loop".into(),
        pump_channels: vec!["pump_2".into()],
        ..Default::default()
    });
    snapshot
}

#[test]
fn pump_of_another_loop_gets_no_pump_tile() {
    let snapshot = with_gpu_loop();
    assert_eq!(fans(&make(&snapshot)), ["speed_00"]);
    let gpu = generate(&snapshot.loops[1], &snapshot, &[]);
    assert!(gpu.tiles.iter().any(|tile| tile.sensor == "speed_pump2"));
    assert!(gpu.tiles.iter().all(|tile| tile.sensor != "nct6798_fan6"));
}

#[test]
fn part_whose_sensor_is_not_in_the_list_gives_no_tile() {
    let mut snapshot = full().snapshot;
    for id in [pressure(), WATER.to_owned(), "nct6798_fan6".to_owned()] {
        snapshot.sensors.remove(&id);
    }
    let dashboard = make(&snapshot);
    let sensors: Vec<&str> = dashboard.tiles.iter().map(|t| t.sensor.as_str()).collect();
    assert_eq!(sensors, [fill_level().as_str(), "loop_1_flow"]);
}

#[test]
fn fans_are_the_channels_on_the_water_temperature() {
    let mut snapshot = with_fans(3);
    set_input(&mut snapshot, "fan_02", "k10temp_tctl");
    assert_eq!(fans(&make(&snapshot)), ["speed_00", "speed_01"]);
}

/// A sensor with these sources, as a Derived sensor.
fn add_derived(snapshot: &mut Snapshot, id: &str, sources: &[&str]) {
    let mut info = sensor(id, id, "temperature", "degC", "derived", "");
    info.derived = Some(DerivedDef {
        function: "difference".into(),
        sources: sources.iter().map(|id| (*id).to_owned()).collect(),
    });
    snapshot.sensors.insert(id.to_owned(), info);
}

#[test]
fn derived_input_counts_as_the_water_temperature() {
    let mut snapshot = with_fans(2);
    add_derived(&mut snapshot, "derived_1", &["k10temp_tctl", WATER]);
    set_input(&mut snapshot, "fan_00", "derived_1");
    set_input(&mut snapshot, "fan_01", "k10temp_tctl");
    assert_eq!(fans(&make(&snapshot)), ["speed_00"]);
}

#[test]
fn derived_of_a_derived_is_no_match() {
    let mut snapshot = with_fans(2);
    add_derived(&mut snapshot, "derived_1", &[WATER]);
    add_derived(&mut snapshot, "derived_2", &["derived_1"]);
    set_input(&mut snapshot, "fan_00", "derived_2");
    assert_eq!(fans(&make(&snapshot)), ["speed_01"]);
}

#[test]
fn graph_sensor_input_is_no_match() {
    let mut snapshot = with_fans(2);
    let graph = sensor("graph_1", "Mixed", "temperature", "degC", "graph", "");
    snapshot.sensors.insert(graph.id.clone(), graph);
    set_input(&mut snapshot, "fan_00", "graph_1");
    assert_eq!(fans(&make(&snapshot)), ["speed_01"]);
}

#[test]
fn fixed_channel_with_an_old_input_is_no_fan() {
    let mut snapshot = with_fans(2);
    snapshot.channels.get_mut("fan_00").expect("fan").control = Control::Fixed;
    assert_eq!(fans(&make(&snapshot)), ["speed_01"]);
}

#[test]
fn no_curve_on_the_water_gives_all_fan_channels() {
    let mut snapshot = with_fans(3);
    snapshot.channels.get_mut("fan_00").expect("fan").control = Control::Hardware;
    snapshot.channels.get_mut("fan_01").expect("fan").control = Control::Fixed;
    set_input(&mut snapshot, "fan_02", "k10temp_tctl");
    assert_eq!(fans(&make(&snapshot)), ["speed_00", "speed_01", "speed_02"]);
    // Also for a Loop without a water temperature sensor.
    snapshot.loops[0].water_temperature = None;
    assert_eq!(fans(&make(&snapshot)).len(), 3);
}

#[test]
fn pump_channel_of_another_loop_is_no_fan() {
    let mut snapshot = with_gpu_loop();
    snapshot.channels.get_mut("fan_00").expect("fan").control = Control::Hardware;
    assert_eq!(fans(&make(&snapshot)), ["speed_00"]);
}

#[test]
fn channel_tiles_take_the_channel_name() {
    let dashboard = make(&with_fans(1));
    for tile in &dashboard.tiles {
        let title = match tile.sensor.as_str() {
            "nct6798_fan6" => "Waterpump",
            "speed_00" => "Fan 0",
            _ => "",
        };
        assert_eq!(tile.title, title, "{}", tile.sensor);
    }
}

#[test]
fn channel_name_of_64_characters_is_cut_to_40() {
    let mut snapshot = full().snapshot;
    let pump = snapshot.channels.get_mut("nct6798_pwm6").expect("pump");
    pump.name = "è".repeat(64);
    let dashboard = make(&snapshot);
    assert_eq!(find(&dashboard, "nct6798_fan6").title, "è".repeat(40));
}

#[test]
fn generated_tiles_take_the_decimals_of_their_unit() {
    let dashboard = make(&full().snapshot);
    assert_eq!(find(&dashboard, WATER).decimals, 1);
    assert_eq!(find(&dashboard, "loop_1_flow").decimals, 0);
    assert_eq!(find(&dashboard, &pressure()).decimals, 0);
}

#[test]
fn generator_sets_no_tile_limit() {
    let dashboard = make(&with_fans(8));
    assert!(
        dashboard
            .tiles
            .iter()
            .all(|tile| tile.warning.is_none() && tile.alarm.is_none())
    );
}

#[test]
fn second_dashboard_of_a_loop_is_main_loop_2() {
    let snapshot = full().snapshot;
    let name = |names: &[&str]| generate(&snapshot.loops[0], &snapshot, names).name;
    assert_eq!(name(&["GPU"]), "Main loop");
    assert_eq!(name(&["Main loop"]), "Main loop 2");
    assert_eq!(name(&["Main loop", "Main loop 3"]), "Main loop 2");
    assert_eq!(name(&["Main loop", "Main loop 2"]), "Main loop 3");
}

#[test]
fn long_loop_name_keeps_room_for_its_number() {
    let mut snapshot = full().snapshot;
    snapshot.loops[0].name = "abcdefghi ".repeat(5)[..45].to_owned();
    let first = make(&snapshot).name;
    assert_eq!(first, "abcdefghi ".repeat(4));
    let second = generate(&snapshot.loops[0], &snapshot, &[&first]).name;
    assert_eq!(second, format!("{} 2", &first[..38]));
}

#[test]
fn generated_dashboard_passes_the_valid_check() {
    for snapshot in [full().snapshot, with_fans(10), with_gpu_loop()] {
        for info in &snapshot.loops {
            assert_eq!(check(&[generate(info, &snapshot, &[])]), Ok(()));
        }
    }
    // More pumps than the grid has places for.
    let mut snapshot = with_fans(400);
    snapshot.loops[0].pump_channels = (0..400).map(|n| format!("fan_{n:02}")).collect();
    assert_eq!(check(&[make(&snapshot)]), Ok(()));
}

#[test]
fn empty_dashboard_takes_the_lowest_free_number() {
    assert_eq!(empty_name(&[]), "Dashboard 1");
    assert_eq!(empty_name(&["Dashboard 1", "Dashboard 3"]), "Dashboard 2");
    assert_eq!(empty_name(&["Main loop", "Dashboard 01"]), "Dashboard 1");
}
