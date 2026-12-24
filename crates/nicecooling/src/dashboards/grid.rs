//! The rules of the grid of a Dashboard: the valid check, the places and the pixel geometry.

use super::{
    COLUMNS, Dashboard, Kind, MAX_CHART_TILES, MAX_DASHBOARDS, MAX_DECIMALS, MAX_NAME_CHARS,
    MAX_ROW_SPAN, MAX_SPAN_MIN, MAX_TEXT_CHARS, MAX_TILES, ROWS, Tile, TileLimit,
};

/// The height of a row, in px.
pub const ROW_HEIGHT: f32 = 60.0;
/// The gap between two columns and between two rows, in px.
pub const GAP: f32 = 12.0;
/// The free rows that Edit mode shows below the last Tile.
const EDIT_ROWS: usize = 8;

/// The first rule that a list of Dashboards breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    /// The number of the Dashboard, from 1. 0 for a fault of the whole list.
    pub dashboard: usize,
    /// The number of the Tile in its Dashboard, from 1.
    pub tile: Option<usize>,
    pub kind: FaultKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaultKind {
    TooManyDashboards,
    TooManyTiles,
    TooManyCharts,
    OutsideGrid,
    UnderMinimumSize,
    /// The Tile covers a cell of the earlier Tile with this number.
    Covers(usize),
    NoSensor,
    /// The field with this name in the file.
    Field(&'static str),
}

/// The valid check: the store and the loader accept a list only when this accepts it.
pub fn check(dashboards: &[Dashboard]) -> Result<(), Fault> {
    if dashboards.len() > MAX_DASHBOARDS {
        return Err(Fault {
            dashboard: 0,
            tile: None,
            kind: FaultKind::TooManyDashboards,
        });
    }
    for (index, dashboard) in dashboards.iter().enumerate() {
        let fault = |tile, kind| Fault {
            dashboard: index + 1,
            tile,
            kind,
        };
        let charts = chart_count(&dashboard.tiles);
        if !has_chars(&dashboard.name, 1, MAX_NAME_CHARS) {
            return Err(fault(None, FaultKind::Field("name")));
        }
        if dashboard.tiles.len() > MAX_TILES {
            return Err(fault(None, FaultKind::TooManyTiles));
        }
        if charts > MAX_CHART_TILES {
            return Err(fault(None, FaultKind::TooManyCharts));
        }
        for (number, tile) in dashboard.tiles.iter().enumerate() {
            tile_fault(tile, &dashboard.tiles[..number])
                .map_or(Ok(()), |kind| Err(fault(Some(number + 1), kind)))?;
        }
    }
    Ok(())
}

pub fn chart_count(tiles: &[Tile]) -> usize {
    tiles.iter().filter(|tile| tile.kind == Kind::Chart).count()
}

fn has_chars(text: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&text.chars().count())
}

fn tile_fault(tile: &Tile, earlier: &[Tile]) -> Option<FaultKind> {
    if let Some(name) = field_fault(tile) {
        return Some(FaultKind::Field(name));
    }
    if !in_grid((tile.col, tile.row), tile.col_span, tile.row_span) {
        return Some(FaultKind::OutsideGrid);
    }
    let (columns, rows) = tile.kind.min_size();
    if tile.col_span < columns || tile.row_span < rows {
        return Some(FaultKind::UnderMinimumSize);
    }
    if tile.kind.has_sensor() && tile.sensor.is_empty() {
        return Some(FaultKind::NoSensor);
    }
    earlier
        .iter()
        .position(|other| covers(other, (tile.col, tile.row), tile.col_span, tile.row_span))
        .map(|index| FaultKind::Covers(index + 1))
}

/// The name of the first field with a value that is not valid.
fn field_fault(tile: &Tile) -> Option<&'static str> {
    let limit = |limit: Option<TileLimit>| limit.is_none_or(|limit| limit.value.is_finite());
    let text = tile.kind != Kind::Text || has_chars(&tile.text, 1, MAX_TEXT_CHARS);
    [
        ("col_span", (1..=COLUMNS).contains(&tile.col_span)),
        ("row_span", (1..=MAX_ROW_SPAN).contains(&tile.row_span)),
        ("title", has_chars(&tile.title, 0, MAX_NAME_CHARS)),
        ("decimals", tile.decimals <= MAX_DECIMALS),
        ("max", is_range(tile.min, tile.max)),
        ("span_min", (1..=MAX_SPAN_MIN).contains(&tile.span_min)),
        ("text", text),
        ("warning", limit(tile.warning)),
        ("alarm", limit(tile.alarm)),
    ]
    .into_iter()
    .find_map(|(name, valid)| (!valid).then_some(name))
}

/// A range has a scale only when its maximum is above its minimum.
pub fn is_range(min: f64, max: f64) -> bool {
    min.is_finite() && max.is_finite() && max > min
}

/// A column and a row.
pub type Place = (usize, usize);

fn in_grid((col, row): Place, col_span: usize, row_span: usize) -> bool {
    col + col_span <= COLUMNS && row + row_span <= ROWS
}

fn covers(tile: &Tile, (col, row): Place, col_span: usize, row_span: usize) -> bool {
    col < tile.col + tile.col_span
        && tile.col < col + col_span
        && row < tile.row + tile.row_span
        && tile.row < row + row_span
}

/// Reading order: by row, then by column.
pub fn sort_reading_order(tiles: &mut [Tile]) {
    tiles.sort_by_key(|tile| (tile.row, tile.col));
}

/// The first free place for a size, in reading order.
pub fn first_free(tiles: &[Tile], col_span: usize, row_span: usize) -> Option<Place> {
    first_free_without(tiles, None, col_span, row_span)
}

fn first_free_without(
    tiles: &[Tile],
    skip: Option<usize>,
    col_span: usize,
    row_span: usize,
) -> Option<Place> {
    (0..ROWS)
        .flat_map(|row| (0..COLUMNS).map(move |col| (col, row)))
        .find(|place| can_place(tiles, skip, *place, col_span, row_span))
}

/// True when every cell of the place is in the grid and free. The cells of the Tile `skip`
/// count as free.
pub fn can_place(
    tiles: &[Tile],
    skip: Option<usize>,
    place: Place,
    col_span: usize,
    row_span: usize,
) -> bool {
    in_grid(place, col_span, row_span)
        && !tiles
            .iter()
            .enumerate()
            .any(|(index, tile)| Some(index) != skip && covers(tile, place, col_span, row_span))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrow {
    Left,
    Right,
    Up,
    Down,
}

/// Alt with an arrow: the next place in that direction where every cell of the Tile is free,
/// over the Tiles in the way.
pub fn key_move(tiles: &[Tile], index: usize, arrow: Arrow) -> Option<Place> {
    let tile = tiles.get(index)?;
    let step = |n: usize| match arrow {
        Arrow::Left => Some((tile.col.checked_sub(n)?, tile.row)),
        Arrow::Right => Some((tile.col + n, tile.row)),
        Arrow::Up => Some((tile.col, tile.row.checked_sub(n)?)),
        Arrow::Down => Some((tile.col, tile.row + n)),
    };
    (1..ROWS)
        .map_while(step)
        .find(|place| can_place(tiles, Some(index), *place, tile.col_span, tile.row_span))
}

/// The size of the Tile on the way to `col_span` x `row_span`: it stops at the minimum size of
/// the kind, at the edges of the grid, at `MAX_ROW_SPAN` and at the last free size.
pub fn resize(tiles: &[Tile], index: usize, col_span: usize, row_span: usize) -> (usize, usize) {
    let tile = &tiles[index];
    let (min_columns, min_rows) = tile.kind.min_size();
    let (col_span, row_span) = (
        col_span.max(min_columns),
        row_span.clamp(min_rows, MAX_ROW_SPAN),
    );
    let place = (tile.col, tile.row);
    let free = |columns, rows| can_place(tiles, Some(index), place, columns, rows);
    // A smaller size is always free. The Tile then grows by one cell at a time on each axis, so
    // a neighbor on one axis does not stop the other.
    let mut size = (tile.col_span.min(col_span), tile.row_span.min(row_span));
    loop {
        let before = size;
        if size.0 < col_span && free(size.0 + 1, size.1) {
            size.0 += 1;
        }
        if size.1 < row_span && free(size.0, size.1 + 1) {
            size.1 += 1;
        }
        if size == before {
            return size;
        }
    }
}

/// The Tile with another kind. It grows to the minimum size of the kind at its place, or moves
/// to the first free place. `None` when no place is free.
pub fn change_kind(tiles: &[Tile], index: usize, kind: Kind) -> Option<Tile> {
    let mut tile = tiles.get(index)?.clone();
    let (min_columns, min_rows) = kind.min_size();
    tile.kind = kind;
    tile.col_span = tile.col_span.max(min_columns);
    tile.row_span = tile.row_span.max(min_rows);
    tile.normalize();
    let place = (tile.col, tile.row);
    if !can_place(tiles, Some(index), place, tile.col_span, tile.row_span) {
        (tile.col, tile.row) =
            first_free_without(tiles, Some(index), tile.col_span, tile.row_span)?;
    }
    Some(tile)
}

/// The Tile that an arrow key selects. `tiles` is in reading order. With no Tile in that
/// direction the selection stays.
pub fn neighbor(tiles: &[Tile], selected: Option<usize>, arrow: Arrow) -> Option<usize> {
    let Some((index, from)) = selected.and_then(|index| Some((index, tiles.get(index)?))) else {
        return (!tiles.is_empty()).then_some(0);
    };
    let nearest = |distance: &dyn Fn(&Tile) -> Option<usize>| {
        tiles
            .iter()
            .enumerate()
            .filter(|(_, tile)| {
                tile.col < from.col + from.col_span && from.col < tile.col + tile.col_span
            })
            .filter_map(|(index, tile)| Some(((distance(tile)?, tile.col), index)))
            .min()
            .map(|(_, index)| index)
    };
    let found = match arrow {
        Arrow::Left => index.checked_sub(1),
        Arrow::Right => (index + 1 < tiles.len()).then_some(index + 1),
        Arrow::Up => nearest(&|tile| from.row.checked_sub(tile.row + tile.row_span)),
        Arrow::Down => nearest(&|tile| tile.row.checked_sub(from.row + from.row_span)),
    };
    found.or(Some(index))
}

fn column_width(grid_width: f32) -> f32 {
    (grid_width - (COLUMNS - 1) as f32 * GAP) / COLUMNS as f32
}

/// `(x, y, width, height)` of a Tile in a grid of this width, in px.
pub fn tile_bounds(tile: &Tile, grid_width: f32) -> (f32, f32, f32, f32) {
    cell_bounds(
        (tile.col, tile.row),
        tile.col_span,
        tile.row_span,
        grid_width,
    )
}

/// `tile_bounds` for a place and a size.
pub fn cell_bounds(
    (col, row): Place,
    col_span: usize,
    row_span: usize,
    grid_width: f32,
) -> (f32, f32, f32, f32) {
    let (column, line) = (column_width(grid_width) + GAP, ROW_HEIGHT + GAP);
    (
        col as f32 * column,
        row as f32 * line,
        col_span as f32 * column - GAP,
        row_span as f32 * line - GAP,
    )
}

/// The height of a count of rows, in px.
pub fn rows_height(rows: usize) -> f32 {
    (rows as f32 * (ROW_HEIGHT + GAP) - GAP).max(0.0)
}

/// The columns and the rows of a drag distance in px, to the nearest cell.
pub fn drag_cells(dx: f32, dy: f32, grid_width: f32) -> (isize, isize) {
    (
        (dx / (column_width(grid_width) + GAP)).round() as isize,
        (dy / (ROW_HEIGHT + GAP)).round() as isize,
    )
}

/// The nearest scroll offset at which the whole Tile shows. A Tile that is higher than the view
/// shows its top.
pub fn scroll_offset(top: f32, bottom: f32, offset: f32, view_height: f32) -> f32 {
    if bottom > offset + view_height {
        (bottom - view_height).min(top)
    } else {
        offset.min(top)
    }
    .max(0.0)
}

/// The rows that a Dashboard has: down to the end of its last Tile.
pub fn used_rows(tiles: &[Tile]) -> usize {
    tiles
        .iter()
        .map(|tile| tile.row + tile.row_span)
        .max()
        .unwrap_or(0)
}

/// The cells of the first `rows` rows that no Tile covers.
pub fn free_cells(tiles: &[Tile], rows: usize) -> Vec<Place> {
    let mut covered = vec![false; rows * COLUMNS];
    for tile in tiles {
        for row in tile.row..tile.row + tile.row_span {
            for col in tile.col..tile.col + tile.col_span {
                if let Some(cell) = covered.get_mut(row * COLUMNS + col) {
                    *cell = true;
                }
            }
        }
    }
    (0..rows * COLUMNS)
        .filter(|cell| !covered[*cell])
        .map(|cell| (cell % COLUMNS, cell / COLUMNS))
        .collect()
}

/// The rows that Edit mode shows.
pub fn edit_rows(tiles: &[Tile]) -> usize {
    (used_rows(tiles) + EDIT_ROWS).min(ROWS)
}
