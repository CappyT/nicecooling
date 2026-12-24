//! The image of the History chart.

mod support;

use nicecooling::history::notes::Note;
use nicecooling::history::query::{ChartPoint, Resolution, SeriesData};
use nicecooling::history::views::SeriesColor;
use nicecooling::i18n::EN;
use nicecooling::model::{AlarmRecord, AppState, Outcome, Response, Severity};
use nicecooling::screens::history::{ChartData, HistoryModel, HistoryUi, Range};
use nicecooling::screens::history_image::{
    drop_fonts_without_bold, image_name, png, svg, title, write,
};
use nicecooling::screens::{Feedback, ScreenInput};
use nicecooling::tokens::Palette;
use resvg::usvg::fontdb::{self, Database, FaceInfo, Source};
use support::fixtures::full;

const T0: i64 = 1_800_000_000;
const HOUR: i64 = 3600;

/// The model of the hour that ends at `T0`. Each selected sensor has the values 30 and 31, with a
/// gap in the middle of the hour.
fn model_of(ui: &HistoryUi, state: &AppState, resolution: Resolution) -> HistoryModel {
    let point = |t: i64, mean: f64| ChartPoint {
        t: T0 - HOUR + t,
        mean,
        min: mean - 0.5,
        max: mean + 0.5,
    };
    let data = ui.selected.iter().map(|id| SeriesData {
        sensor: id.clone(),
        unit: "degC".into(),
        resolution,
        segments: vec![
            vec![point(0, 30.0), point(1000, 31.0)],
            vec![point(2000, 31.0), point(HOUR, 30.0)],
        ],
    });
    let feedback = Feedback::default();
    let input = ScreenInput {
        state,
        now_us: T0 as u64 * 1_000_000,
        locale: EN,
        down_since_us: None,
        feedback: &feedback,
    };
    HistoryModel::build(&input, ui, &ChartData::Loaded(data.collect()), T0, 1680)
}

fn selecting(sensors: &[&str]) -> HistoryUi {
    let mut ui = HistoryUi {
        range: Range::Hour,
        ..HistoryUi::default()
    };
    for sensor in sensors {
        ui.toggle_sensor(sensor);
    }
    ui
}

const FOUR: [&str; 4] = ["nct6798_temp1", "k10temp_tctl", "nct6798_pwm6", "s1"];

fn light() -> Palette {
    Palette::new(false)
}

fn document(ui: &HistoryUi) -> String {
    let model = model_of(ui, &full(), Resolution::Samples);
    svg(&model, &title(EN, ui), EN, &light())
}

/// The number of elements of a class.
fn count(svg: &str, class: &str) -> usize {
    svg.matches(&format!("class=\"{class}\"")).count()
}

/// The lines of the document that hold `part`.
fn lines<'a>(svg: &'a str, part: &str) -> Vec<&'a str> {
    svg.lines().filter(|line| line.contains(part)).collect()
}

#[test]
fn svg_is_1920_by_1080() {
    let svg = document(&selecting(&FOUR));
    assert!(
        svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1920\" height=\"1080\"")
    );
    // One chart is 868 px high: its plot is 820 px, from 48 + 64 + 24 px on.
    let two = selecting(&FOUR[..1]);
    let svg = document(&two);
    assert!(svg.contains("class=\"chart\" transform=\"translate(120 136)\""));
    assert!(svg.contains("0.00,820.00 1680.00,820.00"));
}

#[test]
fn svg_title_is_the_view_name() {
    let mut ui = selecting(&FOUR);
    ui.view = Some(ui.as_view("Loop temperatures", &full()));
    let svg = document(&ui);
    let title = lines(&svg, "class=\"title\"");
    assert!(title[0].contains(">Loop temperatures<"), "{title:?}");
    assert_eq!(lines(&svg, " to 20").len(), 1, "the range");
}

#[test]
fn svg_title_is_history_without_a_view() {
    assert!(document(&selecting(&FOUR)).contains(">History</text>"));
}

#[test]
fn svg_has_one_line_and_one_legend_row_for_each_shown_series() {
    let svg = document(&selecting(&FOUR));
    // Each Series has a line on both sides of its gap.
    assert_eq!(count(&svg, "series"), 4 * 2);
    assert_eq!(count(&svg, "legend"), 4);
    assert!(svg.contains(">Water temperature (°C), min 29.5, max 31.5</text>"));
}

#[test]
fn hidden_series_is_not_in_the_svg() {
    let mut ui = selecting(&FOUR);
    ui.toggle_series("nct6798_temp1");
    let svg = document(&ui);
    assert_eq!(count(&svg, "series"), 3 * 2);
    assert_eq!(count(&svg, "legend"), 3);
    assert!(!svg.contains("Water temperature"));
}

fn note(t: i64, text: &str) -> Note {
    Note {
        id: t,
        t,
        text: text.into(),
    }
}

#[test]
fn svg_has_fill_band_gap_marker_and_note() {
    let mut ui = selecting(&FOUR[..1]);
    ui.setup_mut(FOUR[0]).fill = true;
    ui.notes = vec![note(T0 - 60, "Fan curve changed")];
    let mut state = full();
    state.snapshot.alarm_history = vec![AlarmRecord {
        instance: "a1".into(),
        event: "leakshield.leak-alarm".into(),
        severity: Severity::Alarm,
        source: "s".into(),
        response: Response::Notify,
        raised_us: (T0 - 600) as u64 * 1_000_000,
        cleared_us: None,
        outcome: Outcome::None,
        closed_by_restart: false,
        details: Default::default(),
    }];
    let model = model_of(&ui, &state, Resolution::Minutes);
    let svg = svg(&model, "History", EN, &light());
    let areas = lines(&svg, "class=\"area\"");
    let with = |opacity: &str| areas.iter().filter(|area| area.contains(opacity)).count();
    assert_eq!((with("\"0.100\""), with("\"0.200\"")), (2, 2));
    assert_eq!(count(&svg, "gap"), 1);
    assert!(svg.contains(">No data: the app did not run</text>"));
    assert_eq!(count(&svg, "marker"), 1);
    assert_eq!(count(&svg, "note"), 1);
    // The Note is near the right edge: its text is at the left of its line.
    let text = lines(&svg, ">Fan curve changed<");
    assert!(text[0].contains("text-anchor=\"end\""), "{text:?}");
}

#[test]
fn note_text_is_cut_at_40_characters() {
    let mut ui = selecting(&FOUR[..1]);
    ui.notes = vec![
        note(T0 - 3000, &"x".repeat(60)),
        note(T0 - 2000, &"y".repeat(40)),
    ];
    let svg = document(&ui);
    assert!(svg.contains(&format!(">{}...</text>", "x".repeat(40))));
    assert!(svg.contains(&format!(">{}</text>", "y".repeat(40))));
}

/// The fill of the ground: the first rectangle.
fn ground(svg: &str) -> &str {
    let rect = lines(svg, "<rect width=\"1920\"")[0];
    &rect[rect.find('#').unwrap()..][..7]
}

#[test]
fn dark_palette_gives_the_dark_background() {
    let model = model_of(&selecting(&FOUR), &full(), Resolution::Samples);
    let of = |p: &Palette| svg(&model, "History", EN, p);
    let (light, dark) = (of(&Palette::new(false)), of(&Palette::new(true)));
    assert_eq!(ground(&light), "#ffffff");
    let dark = u8::from_str_radix(&ground(&dark)[1..3], 16).unwrap();
    assert!(dark < 0x60, "{dark:x}");
}

#[test]
fn svg_custom_color_is_the_same_in_both_palettes() {
    let mut ui = selecting(&FOUR);
    ui.setup_mut(FOUR[1]).color = Some(SeriesColor::Custom(0x3A_944A));
    let model = model_of(&ui, &full(), Resolution::Samples);
    for dark in [false, true] {
        let svg = svg(&model, "History", EN, &Palette::new(dark));
        // Two lines and the color mark.
        assert_eq!(svg.matches("stroke=\"#3a944a\"").count(), 3);
    }
}

#[test]
fn svg_text_is_escaped() {
    let mut state = full();
    let sensor = state.snapshot.sensors.get_mut(FOUR[0]).unwrap();
    sensor.name = "<b>\"A\" & B\u{1}".into();
    let model = model_of(&selecting(&FOUR[..1]), &state, Resolution::Samples);
    let svg = svg(&model, "a < b", EN, &light());
    assert!(svg.contains(">a &lt; b</text>"));
    assert!(svg.contains("&lt;b&gt;&quot;A&quot; &amp; B  (°C)"));
    assert!(!svg.contains('\u{1}'));
}

#[test]
fn svg_has_no_cursor_line() {
    let mut ui = selecting(&FOUR);
    let without = document(&ui);
    ui.cursor = Some(T0 - 60);
    assert_eq!(document(&ui), without);
}

#[test]
fn svg_asks_for_the_font_list() {
    assert!(
        document(&selecting(&FOUR)).contains("font-family=\"Adwaita Sans, Inter, sans-serif\"")
    );
}

#[test]
fn svg_legend_has_4_columns_at_most() {
    let sensors: Vec<String> = (0..9).map(|i| format!("s{i}")).collect();
    let sensors: Vec<&str> = sensors.iter().map(String::as_str).collect();
    let svg = document(&selecting(&sensors));
    let places: Vec<(String, String)> = lines(&svg, "class=\"legend\"")
        .iter()
        .map(|line| {
            let of = |name: &str| {
                let start = line.find(name).unwrap() + name.len();
                line[start..].split('"').next().unwrap().to_owned()
            };
            (of(" x=\""), of(" y=\""))
        })
        .collect();
    assert_eq!(places.len(), 9);
    let mut columns: Vec<&String> = places.iter().map(|place| &place.0).collect();
    columns.sort();
    columns.dedup();
    assert_eq!(columns.len(), 4);
    // The rows fill the first line from the left, then the next line.
    assert_eq!(places[3].1, places[0].1);
    assert_ne!(places[4].1, places[0].1);
    assert_eq!(places[4].0, places[0].0);
    // A long name truncates and the numbers stay.
    let mut state = full();
    let sensor = state.snapshot.sensors.get_mut(FOUR[0]).unwrap();
    sensor.name = "A very long name of a sensor on the radiator".into();
    let model = model_of(&selecting(&FOUR[..1]), &state, Resolution::Samples);
    let svg = plain_svg(&model);
    assert!(svg.contains("... (°C), min 29.5, max 31.5</text>"));
}

fn plain_svg(model: &HistoryModel) -> String {
    svg(model, "History", EN, &light())
}

#[test]
fn fixed_limits_cut_the_line_in_the_svg() {
    let mut ui = selecting(&FOUR[..1]);
    ui.limits.insert("degC".into(), (20.0, 30.5));
    let svg = document(&ui);
    let series = lines(&svg, "class=\"series\"");
    // From 30 up to 30.5, which is the upper edge in the middle of the first run.
    let x = 500.0 / 3600.0 * 1680.0;
    assert!(series[0].contains(&format!(" {x:.2},0.00\"")), "{series:?}");
    assert!(!series.iter().any(|line| line.contains(",-")));
}

/// The pixels of the image: `image` reads the PNG again.
fn pixels(svg: &str) -> image::RgbaImage {
    let png = png(svg).expect("a PNG");
    image::load_from_memory(&png).expect("the PNG").to_rgba8()
}

#[test]
fn png_is_1920_by_1080() {
    let image = pixels(&document(&selecting(&FOUR)));
    assert_eq!(image.dimensions(), (1920, 1080));
    // The text draws: the title has dark pixels on the light ground.
    let title = image::imageops::crop_imm(&image, 48, 48, 200, 48).to_image();
    assert!(title.pixels().any(|pixel| pixel.0[0] < 0x80));
    // `NICECOOLING_IMAGE_DIR` keeps the images of both themes for a look at them.
    if let Some(dir) = std::env::var_os("NICECOOLING_IMAGE_DIR") {
        let mut ui = selecting(&[
            "nct6798_temp1",
            "k10temp_tctl",
            "nct6798_pwm6",
            "loop_1_flow",
        ]);
        ui.setup_mut("nct6798_temp1").fill = true;
        ui.setup_mut("nct6798_temp1").width = 4;
        ui.notes = vec![note(
            T0 - 3300,
            "Fan curve changed, 40% floor and a longer text",
        )];
        let model = model_of(&ui, &full(), Resolution::Minutes);
        for (name, dark) in [("light", false), ("dark", true)] {
            let svg = svg(&model, "Loop temperatures", EN, &Palette::new(dark));
            let path = std::path::Path::new(&dir).join(format!("history-image-{name}.png"));
            std::fs::write(path, png(&svg).unwrap()).unwrap();
        }
    }
}

#[test]
fn png_corner_pixel_has_the_background_color_of_the_theme() {
    let model = model_of(&selecting(&FOUR), &full(), Resolution::Samples);
    for dark in [false, true] {
        let svg = svg(&model, "History", EN, &Palette::new(dark));
        let ground = u32::from_str_radix(&ground(&svg)[1..], 16).unwrap();
        let [_, r, g, b] = ground.to_be_bytes();
        assert_eq!(pixels(&svg).get_pixel(0, 0).0, [r, g, b, 255]);
    }
}

#[test]
fn png_has_pixels_in_the_color_of_the_series() {
    let mut ui = selecting(&FOUR[..1]);
    let setup = ui.setup_mut(FOUR[0]);
    setup.color = Some(SeriesColor::Custom(0x3A_944A));
    setup.width = 4;
    let image = pixels(&document(&ui));
    let green = [0x3A, 0x94, 0x4A, 255];
    let count = image.pixels().filter(|pixel| pixel.0 == green).count();
    assert!(count > 100, "{count} pixels");
}

#[test]
fn unknown_font_family_still_gives_a_png() {
    let svg = document(&selecting(&FOUR));
    let svg = svg.replace(
        "Adwaita Sans, Inter, sans-serif",
        "No Such Font, sans-serif",
    );
    let image = pixels(&svg);
    let title = image::imageops::crop_imm(&image, 48, 48, 200, 48).to_image();
    assert!(
        title.pixels().any(|pixel| pixel.0[0] < 0x80),
        "the text draws"
    );
}

#[test]
fn proposed_png_name_has_both_times() {
    use chrono::{Local, TimeZone as _};
    let at = |day: u32| {
        let time = Local.with_ymd_and_hms(2026, 11, day, 17, 13, 5);
        time.unwrap().timestamp()
    };
    assert_eq!(
        image_name((at(24), at(25))),
        "nicecooling-history-20261124T171305-20261125T171305.png"
    );
}

#[test]
fn image_write_error_removes_the_part_file() {
    let dir = std::env::temp_dir().join(format!("nicecooling-image-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // The chosen name is a directory with a file: the rename fails.
    let path = dir.join("out.png");
    std::fs::create_dir_all(path.join("sub")).unwrap();
    assert!(write(&path, b"png").is_err());
    let names = || -> Vec<_> {
        let files = std::fs::read_dir(&dir).unwrap();
        files.map(|file| file.unwrap().file_name()).collect()
    };
    assert_eq!(names(), ["out.png"]);
    std::fs::remove_dir_all(&path).unwrap();
    write(&path, b"png").unwrap();
    assert_eq!(names(), ["out.png"]);
    assert_eq!(std::fs::read(&path).unwrap(), b"png");
    assert!(write(&dir.join("none/out.png"), b"png").is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn svg_cuts_the_corners_of_a_series() {
    let svg = document(&selecting(&FOUR));
    let series = lines(&svg, "class=\"series\"");
    assert!(!series.is_empty());
    assert!(
        series
            .iter()
            .all(|line| line.contains("stroke-linejoin=\"bevel\""))
    );
}

#[test]
fn image_keeps_a_part_file_of_the_user() {
    let dir = std::env::temp_dir().join(format!("nicecooling-image-part-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("out.png");
    let own = dir.join("out.png.part");
    std::fs::write(&own, "of the user").unwrap();
    write(&path, b"png").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"png");
    assert_eq!(std::fs::read_to_string(&own).unwrap(), "of the user");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn svg_gap_label_is_in_the_gap_or_away() {
    // The gap goes from second 1000 to second 2000: its middle is at 700 of 1680 px.
    let svg = document(&selecting(&FOUR));
    let label = lines(&svg, ">No data: the app did not run<");
    assert_eq!(label.len(), 1);
    assert!(
        label[0].contains("x=\"700\"") && label[0].contains("text-anchor=\"middle\""),
        "{label:?}"
    );
    let mut model = model_of(&selecting(&FOUR), &full(), Resolution::Samples);
    model.gap_label = "x".repeat(80);
    assert!(!plain_svg(&model).contains(&"x".repeat(80)), "no room");
}

#[test]
fn svg_column_of_the_values_has_room_for_long_labels() {
    let mut ui = selecting(&FOUR[..1]);
    ui.limits.insert("degC".into(), (-999_999.5, 1_000_000.0));
    let svg = document(&ui);
    let chart = lines(&svg, "class=\"chart\"")[0];
    let start = chart.find("translate(").unwrap() + 10;
    let x: f32 = chart[start..].split(' ').next().unwrap().parse().unwrap();
    // "-999 999.500" at 16 px needs more than the 72 px of a short label.
    assert!(x > 48.0 + 72.0 + 10.0, "{chart}");
}

/// A font database with faces of these families and weights.
fn fonts(faces: &[(&str, u16)]) -> Database {
    let mut fonts = Database::new();
    for (family, weight) in faces {
        fonts.push_face_info(FaceInfo {
            id: fontdb::ID::dummy(),
            source: Source::Binary(std::sync::Arc::new([0_u8; 0])),
            index: 0,
            families: vec![((*family).to_owned(), fontdb::Language::English_UnitedStates)],
            post_script_name: String::new(),
            style: fontdb::Style::Normal,
            weight: fontdb::Weight(*weight),
            stretch: fontdb::Stretch::Normal,
            monospaced: false,
        });
    }
    fonts
}

/// The families of a database after the rule of the image.
fn families(faces: &[(&str, u16)]) -> Vec<String> {
    let mut fonts = fonts(faces);
    drop_fonts_without_bold(&mut fonts);
    let mut names: Vec<_> = fonts.faces().map(|f| f.families[0].0.clone()).collect();
    names.dedup();
    names
}

#[test]
fn image_takes_the_first_family_with_a_bold_face() {
    let inter = [("Inter", 400), ("Inter", 700)];
    // Adwaita Sans ships as one variable font.
    let variable = [&[("Adwaita Sans", 400)], &inter[..]].concat();
    assert_eq!(families(&variable), ["Inter"]);
    let both = [&[("Adwaita Sans", 400), ("Adwaita Sans", 700)], &inter[..]].concat();
    assert_eq!(families(&both), ["Adwaita Sans", "Inter"]);
    assert_eq!(
        families(&[("Adwaita Sans", 400), ("Cantarell", 400)]),
        ["Cantarell"]
    );
}
