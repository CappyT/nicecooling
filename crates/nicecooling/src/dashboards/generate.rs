//! A Dashboard from the parts of a Loop. The result has no link to the Loop.

use super::grid::{first_free, sort_reading_order};
use super::{Dashboard, Kind, MAX_NAME_CHARS, MAX_TILES, Tile};
use crate::model::{ChannelInfo, Control, LoopInfo, Snapshot};
use crate::screens::dashboards::default_decimals;
use crate::screens::leakshield::charts::GAUGE_MAX;

const MAX_FANS: usize = 8;

/// The Dashboard of a Loop: one Tile for each part that has a sensor in the sensor list.
/// `names` holds the names of the Dashboards that exist.
pub fn generate(loop_info: &LoopInfo, snapshot: &Snapshot, names: &[&str]) -> Dashboard {
    let mut tiles: Vec<Tile> = Vec::new();
    let mut add = |kind, size: (usize, usize), sensor: &str, title: &str| {
        let Some(info) = snapshot.sensors.get(sensor) else {
            return;
        };
        if tiles.len() >= MAX_TILES {
            return;
        }
        let Some((col, row)) = first_free(&tiles, size.0, size.1) else {
            return;
        };
        tiles.push(Tile {
            col,
            row,
            col_span: size.0,
            row_span: size.1,
            sensor: sensor.to_owned(),
            title: cut(title, MAX_NAME_CHARS),
            decimals: default_decimals(&info.unit),
            max: if kind == Kind::Gauge {
                GAUGE_MAX
            } else {
                100.0
            },
            ..Tile::new(kind)
        });
    };
    if let Some(leakshield) = &loop_info.leakshield {
        add(Kind::Gauge, (3, 3), &format!("{leakshield}_pressure"), "");
        add(Kind::Bar, (3, 1), &format!("{leakshield}_fill_level"), "");
    }
    if let Some(flow) = &loop_info.flow {
        add(Kind::Value, (3, 1), flow, "");
    }
    if let Some(water) = &loop_info.water_temperature {
        add(Kind::Chart, (6, 2), water, "");
    }
    let pumps = loop_info
        .pump_channels
        .iter()
        .filter_map(|id| snapshot.channels.get(id));
    let fans = fan_channels(loop_info, snapshot);
    let with_speed = |channel: &&ChannelInfo| {
        channel
            .fan_sensor
            .as_ref()
            .is_some_and(|sensor| snapshot.sensors.contains_key(sensor))
    };
    for channel in pumps.chain(fans.into_iter().filter(with_speed).take(MAX_FANS)) {
        if let Some(speed) = &channel.fan_sensor {
            add(Kind::Value, (3, 1), speed, &channel.name);
        }
    }
    for tile in &mut tiles {
        tile.normalize();
    }
    sort_reading_order(&mut tiles);
    Dashboard {
        name: free_name(&loop_info.name, names),
        tiles,
    }
}

/// The fan Channels of a Loop, in the order of the Channels screen: those with a Curve on the
/// water temperature of the Loop, else every Channel that is no Pump channel.
fn fan_channels<'a>(loop_info: &LoopInfo, snapshot: &'a Snapshot) -> Vec<&'a ChannelInfo> {
    let fans: Vec<&ChannelInfo> = snapshot
        .channels
        .values()
        .filter(|channel| !channel.is_pump)
        .collect();
    let reads_water = |channel: &ChannelInfo| {
        let (Some(water), Some(input)) = (&loop_info.water_temperature, &channel.curve.input)
        else {
            return false;
        };
        input == water
            || snapshot
                .sensors
                .get(input)
                .and_then(|sensor| sensor.derived.as_ref())
                .is_some_and(|derived| derived.sources.contains(water))
    };
    let on_water: Vec<&ChannelInfo> = fans
        .iter()
        .copied()
        .filter(|channel| channel.control == Control::Curve && reads_water(channel))
        .collect();
    if on_water.is_empty() { fans } else { on_water }
}

fn cut(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

/// The name of the Loop, with the lowest number from 2 up when a Dashboard has the name.
fn free_name(name: &str, names: &[&str]) -> String {
    let first = cut(name, MAX_NAME_CHARS);
    if !names.contains(&first.as_str()) {
        return first;
    }
    let mut number = 2;
    loop {
        let suffix = format!(" {number}");
        let next = cut(name, MAX_NAME_CHARS - suffix.len()) + &suffix;
        if !names.contains(&next.as_str()) {
            return next;
        }
        number += 1;
    }
}

/// "Dashboard <n>" with the lowest free number. The word is the same in every language.
pub fn empty_name(names: &[&str]) -> String {
    let mut number = 1;
    loop {
        let name = format!("Dashboard {number}");
        if !names.contains(&name.as_str()) {
            return name;
        }
        number += 1;
    }
}
