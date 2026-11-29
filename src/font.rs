use eframe::egui;
use font_kit::handle::Handle;
use font_kit::source::SystemSource;

pub fn load_fonts(ctx: &egui::Context) {
    let sys = SystemSource::new();
    let font = ["Microsoft YaHei UI", "PingFang SC", "Noto Sans CJK SC"]
        .into_iter()
        .find_map(|name| {
            let family = sys.select_family_by_name(name).ok()?;
            let handle = family.fonts().get(1).or_else(|| family.fonts().first())?;
            let font_index = match handle {
                Handle::Path { font_index, .. } | Handle::Memory { font_index, .. } => *font_index,
            };
            let bytes = handle.load().ok()?.copy_font_data()?;
            let mut font = egui::FontData::from_owned(bytes.to_vec());
            font.index = font_index;
            Some((name.to_string(), font))
        });
    let Some((font_name, font)) = font else {
        return;
    };
    let mut font_defs = egui::FontDefinitions::default();
    font_defs.font_data.insert(font_name.clone(), font.into());
    font_defs
        .families
        .get_mut(&egui::FontFamily::Proportional)
        .unwrap()
        .insert(0, font_name);
    ctx.set_fonts(font_defs);
}
