use super::*;
use crate::preset_pack::Look;
use std::path::Path;

fn apply(edit: &mut Edit, i: usize, cx: &mut Context<Gallery>) {
    let Some(look) = edit.library.looks.get(i) else { return };
    let edge = look.outer_outline.unwrap_or_default();
    let shadow = look.drop_shadow.unwrap_or_default();
    let values = [look.fill.clone(), look.outline.clone(), look.outline_width.to_string(),
        format!("#{:08X}", edge.color_argb), edge.width.to_string(), format!("#{:08X}", shadow.color_argb),
        shadow.x.to_string(), shadow.y.to_string(), shadow.blur.to_string()];
    for ((field, _), value) in edit.fields[1..4].iter().chain(&edit.effects).zip(values) {
        field.update(cx, |input, cx| input.set_text(value, cx));
    }
    edit.outer_outline = look.outer_outline.is_some();
    edit.drop_shadow = look.drop_shadow.is_some();
    edit.shadow = look.shadow;
    edit.border_join = look.border_join;
    edit.color_picker_open = None;
    edit.error = None;
    edit.library_open = false;
    edit.notice = None;
}

fn save(edit: &mut Edit, cx: &gpui::App) -> Result<(), String> {
    let style = edit.draft(cx)?;
    edit.library.save(Look {
        name: edit.save_name.read(cx).text().trim().into(), category: edit.save_category.read(cx).text().trim().into(),
        fill: format!("#{:02X}{:06X}", style.fill_alpha, style.fill), outline: format!("#{:06X}", style.outline),
        outline_width: style.outline_width, border_join: style.border_join, shadow: style.shadow,
        outer_outline: style.outer_outline, drop_shadow: style.drop_shadow,
    })
}

fn sample(look: &Look) -> impl IntoElement + use<> {
    let fill = crate::ymmp::parse_argb_hex(&look.fill).unwrap();
    let edge = crate::ymmp::parse_argb_hex(&look.outline).unwrap();
    let glyph = |x: f32, y: f32, color: u32| div().absolute().left(px(10. + x)).top(px(3. + y))
        .text_size(px(15.)).text_color(rgba(color.rotate_left(8))).child("Aa");
    let border = |r: f32, color| [(-r, 0.), (r, 0.), (0., -r), (0., r)].map(|(x,y)| glyph(x,y,color));
    div().relative().w(px(42.)).h(px(28.)).overflow_hidden().bg(rgba(0x747474ff))
        .when_some(look.drop_shadow, |d,s| d.child(glyph(s.x.signum() as f32 * 4., s.y.signum() as f32 * 4., s.color_argb)))
        .when_some(look.outer_outline, |d,e| d.children(border(2.,e.color_argb)))
        .when(look.outline_width > 0, |d| d.children(border(1.,edge)))
        .when(look.shadow.is_some(), |d| d.child(glyph(2.,2.,edge)))
        .child(glyph(0.,0.,fill))
}

pub(super) fn panel(edit: &Edit, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement + use<> {
    let pick = |i| cx.listener(move |view, _: &gpui::ClickEvent, _, cx| {
        if let Some(edit) = &mut view.caption_style { apply(edit, i, cx); cx.notify(); }
    });
    let row = || div().flex().items_center().flex_shrink_0().gap(px(5.));
    let quick = row().flex_wrap().child("かんたんスタイル")
        .children(edit.library.looks.iter().take(3).enumerate().map(|(i, look)| {
            file_button(look.name.clone(), ("caption-look", i), palette, pick(i))
        }))
        .child(file_button(if edit.library_open { "一覧を閉じる" } else { "ライブラリ" }, "caption-library", palette,
            cx.listener(|view, _, _, cx| {
                if let Some(edit) = &mut view.caption_style { edit.library_open = !edit.library_open; cx.notify(); }
            })));
    let panel = div().flex().flex_col().flex_shrink_0().gap(px(5.)).child(quick)
        .children(edit.notice.clone().map(|msg| div().text_color(palette.foreground).child(msg)));
    if !edit.library_open { return panel; }
    let query = edit.search.read(cx).text().trim().to_lowercase();
    let matches = edit.library.looks.iter().enumerate().filter(|(i, look)| {
        (!edit.favorites_only || edit.library.favorite(*i)) && edit.category.as_ref().is_none_or(|c| c == &look.category)
            && (query.is_empty() || look.name.to_lowercase().contains(&query) || look.category.to_lowercase().contains(&query))
    });
    let category = edit.category.clone().unwrap_or_else(|| "すべて".into());
    let manage = |label: &'static str, id: &'static str, op: fn(&mut Edit, &gpui::App) -> Result<(), String>| {
        file_button(label, id, palette, cx.listener(move |view, _, _, cx| {
            let Some(edit) = &mut view.caption_style else { return };
            if edit.is_composing(cx) { return; }
            edit.notice = Some(match op(edit, cx) {
                Ok(()) => { edit.category = None; edit.favorites_only = false;
                    edit.search.update(cx, |input, cx| input.set_text(String::new(), cx)); format!("{label}しました") },
                Err(error) => error,
            });
            cx.notify();
        }))
    };
    panel.child(row().child(div().flex_1().min_w_0().child(edit.search.clone()))
        .child(file_button(format!("分類: {category}"), "caption-category", palette, cx.listener(|view, _, _, cx| {
            if let Some(edit) = &mut view.caption_style {
                edit.category = edit.library.looks.iter().map(|l| &l.category).filter(|c| edit.category.as_ref().is_none_or(|old| *c > old)).min().cloned();
                cx.notify();
            }
        })).max_w(px(145.)).overflow_hidden())
        .child(file_button(if edit.favorites_only { "★ お気に入りのみ" } else { "☆ お気に入り" }, "caption-favorites", palette,
            cx.listener(|view, _, _, cx| { if let Some(edit) = &mut view.caption_style { edit.favorites_only = !edit.favorites_only; cx.notify(); } }))))
        .child(div().id("caption-presets").flex().flex_col().gap(px(3.)).max_h(px(152.)).overflow_y_scroll()
            .when(matches.clone().next().is_none(), |d| d.child("一致する書式はありません"))
            .children(matches.map(|(i, look)| row()
                .child(file_button(if edit.library.favorite(i) { "★" } else { "☆" }, ("look-star",i), palette, cx.listener(move |view, _, _, cx| {
                    if let Some(edit) = &mut view.caption_style { edit.notice = edit.library.toggle(i).err(); cx.notify(); }
                })))
                .child(sample(look))
                .child(div().flex_1().min_w_0().truncate().child(format!("{} / {}", look.category, look.name)))
                .child(file_button("選択", ("look-apply",i), palette, pick(i)))
                .when(edit.library.local(i), |r| r.child(file_button("削除", ("look-remove",i), palette, cx.listener(move |view, _, _, cx| {
                    if let Some(edit) = &mut view.caption_style { edit.notice = edit.library.remove(i).err(); edit.category = None; cx.notify(); }
                })))))))
        .child(row().child("名前").child(edit.save_name.clone()).child("分類").child(edit.save_category.clone()).child(manage("書式を保存", "look-save", save)))
        .child(row().child(edit.path.clone())
            .child(manage("JSON読込", "look-import", |edit, cx| edit.library.import(Path::new(edit.path.read(cx).text().trim()))))
            .child(manage("自分の書式を書出", "look-export", |edit, cx| edit.library.export(Path::new(edit.path.read(cx).text().trim())))))
}
