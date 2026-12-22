use super::*;

const FROM_YJS: &[u8] = include_bytes!("../fixtures/from_yjs.bin");

fn fixture() -> NotebookDoc {
    let doc = NotebookDoc::new();
    doc.apply_update(FROM_YJS).expect("the yjs fixture applies");
    doc
}

fn text_of(b: &Block) -> &RichText {
    match &b.kind {
        BlockKind::Title(t) | BlockKind::Paragraph(t) => t,
        BlockKind::Heading { text, .. } | BlockKind::Callout { text, .. } => text,
        other => panic!("no text in {other:?}"),
    }
}

fn bold() -> Marks {
    Marks { bold: true, ..Marks::default() }
}

#[test]
fn reads_every_block_type_written_by_yjs() {
    let blocks = fixture().blocks();
    let ids: Vec<_> = blocks.iter().map(|b| b.id.as_str()).collect();
    assert_eq!(ids, ["title", "focus", "cr", "qa", "todo", "h", "d"]);

    assert_eq!(blocks[0].kind, BlockKind::Title(RichText::plain("Semana 52")));
    let BlockKind::Callout { tone, icon, text } = &blocks[1].kind else { panic!() };
    assert_eq!((tone.as_str(), icon.as_str()), ("violet", "🎯"));
    assert_eq!(text.text, "Foco: cerrar OnSwitch ñ");
    assert_eq!(text.spans, vec![(0..5, bold())]);

    let BlockKind::Table { label, tone, columns, rows } = &blocks[2].kind else { panic!() };
    assert_eq!((label.as_str(), tone.as_str()), ("En code review", "violet"));
    assert_eq!(columns.iter().map(|c| (c.id.as_str(), c.kind.key())).collect::<Vec<_>>(), [("ticket", "id"), ("title", "text"), ("next", "text"), ("who", "person"), ("pr", "link")]);
    assert_eq!(rows[0].cells[0].text, "FEAT-F90");
    assert_eq!(rows[0].cells[2].text, "Esperar a Alex");
    assert_eq!(rows[0].cells[2].spans, vec![(10..14, Marks { italic: true, ..Marks::default() })]);

    let BlockKind::Checklist(items) = &blocks[4].kind else { panic!() };
    assert_eq!(items[0].text.spans, vec![(12..18, Marks { link: Some("https://x.y".into()), ..Marks::default() })]);
    assert_eq!((items[0].checked, items[1].checked), (false, true));
    assert_eq!(items[1].text.spans[0].1, Marks { strike: true, ..Marks::default() });

    assert_eq!(blocks[5].kind, BlockKind::Heading { level: 3, text: RichText::plain("Notas") });
    assert_eq!(blocks[6].kind, BlockKind::Divider);
}

#[test]
fn byte_offsets_handle_multibyte_text() {
    let doc = fixture();
    let field = Field::Block("focus".into());
    // "Foco: cerrar OnSwitch ñ" — the ñ is two bytes, so the end is 24.
    doc.edit_text(&field, &[TextEdit { range: 24..24, insert: "!".into(), marks: Marks::default() }]).unwrap();
    let blocks = doc.blocks();
    assert_eq!(text_of(&blocks[1]).text, "Foco: cerrar OnSwitch ñ!");
}

#[test]
fn typing_inside_a_mark_can_inherit_it_or_not() {
    let doc = fixture();
    let field = Field::Block("focus".into());
    doc.edit_text(&field, &[TextEdit { range: 2..2, insert: "X".into(), marks: bold() }]).unwrap();
    doc.edit_text(&field, &[TextEdit { range: 6..6, insert: "Y".into(), marks: Marks::default() }]).unwrap();
    let t = text_of(&doc.blocks()[1]).clone();
    assert_eq!(t.text, "FoXco:Y cerrar OnSwitch ñ");
    assert_eq!(t.spans, vec![(0..6, bold())]);
    assert_eq!(t.marks_at(3), bold());
}

#[test]
fn concurrent_edits_from_both_sides_converge() {
    let app = fixture();
    let bridge = fixture();
    let field = Field::Block("title".into());
    let mine = app.edit_text(&field, &[TextEdit { range: 9..9, insert: " (yo)".into(), marks: Marks::default() }]).unwrap();
    let theirs = bridge.set_mark(&field, 0..6, Mark::Bold, true).unwrap();
    app.apply_update(&theirs).unwrap();
    bridge.apply_update(&mine).unwrap();
    assert_eq!(app.blocks(), bridge.blocks());
    let t = text_of(&app.blocks()[0]).clone();
    assert_eq!((t.text.as_str(), t.spans.clone()), ("Semana 52 (yo)", vec![(0..6, bold())]));
}

#[test]
fn moves_keep_rich_text() {
    let doc = fixture();
    doc.move_row("cr", "f90", "qa", None).unwrap();
    doc.move_block("todo", Some("title")).unwrap();
    let blocks = doc.blocks();
    let ids: Vec<_> = blocks.iter().map(|b| b.id.as_str()).collect();
    assert_eq!(ids, ["todo", "title", "focus", "cr", "qa", "h", "d"]);
    // "En QA" had only Ticket and Título: the filled columns it lacked came along,
    // and "Título" matched by name although its id differs.
    let BlockKind::Table { columns, rows, .. } = &blocks[4].kind else { panic!() };
    assert_eq!(columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Ticket", "Título", "Siguiente", "Quién", "PR"]);
    assert_eq!(rows[0].cells[1].text, "OnSwitch: agua");
    assert_eq!(rows[0].cells[2].spans.len(), 1);
    let BlockKind::Checklist(items) = &blocks[0].kind else { panic!() };
    assert_eq!(items[0].text.spans[0].1.link.as_deref(), Some("https://x.y"));
}

#[test]
fn errors_name_the_missing_element() {
    let doc = fixture();
    let e = doc.edit_text(&Field::Block("nope".into()), &[]).unwrap_err();
    assert_eq!(e.0, "no block with id nope");
    assert!(doc.set_checked("todo", "zzz", true).is_err());
    assert!(doc.edit_text(&Field::Block("d".into()), &[]).is_err());
}

/// Writes `from_yrs.bin` for packages/core/notebook/fixture.test.ts, which
/// checks that yjs reads these edits the same way.
#[test]
fn cross_check_writes_from_yrs() {
    let doc = fixture();
    let before = doc.encode_state();
    let title = Field::Block("title".into());
    doc.set_mark(&title, 0..6, Mark::Bold, true).unwrap();
    doc.edit_text(&title, &[TextEdit { range: 9..9, insert: " 🚀".into(), marks: Marks::default() }]).unwrap();
    doc.insert_block(Some("focus"), "paragraph", "p-new").unwrap();
    doc.edit_text(&Field::Block("p-new".into()), &[TextEdit { range: 0..0, insert: "Hola".into(), marks: Marks::default() }])
        .unwrap();
    doc.move_row("cr", "f90", "qa", None).unwrap();
    doc.move_block("cr", Some("todo")).unwrap();
    doc.set_checked("todo", "i1", true).unwrap();
    doc.insert_column("qa", "monto", "Monto", ColumnKind::Number).unwrap();
    let cell = Field::Cell { block: "qa".into(), row: "f90".into(), column: "monto".into() };
    doc.edit_text(&cell, &[TextEdit { range: 0..0, insert: "12".into(), marks: Marks::default() }]).unwrap();

    // Everything the app changed, relative to the fixture.
    let base = NotebookDoc::new();
    base.apply_update(&before).unwrap();
    let sv = base.doc.transact().state_vector();
    let diff = doc.doc.transact().encode_diff_v1(&sv);
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/notebook/fixtures/from_yrs.bin");
        std::fs::write(path, &diff).unwrap();
    }
    base.apply_update(&diff).unwrap();
    assert_eq!(base.blocks(), doc.blocks());
}

#[test]
fn undo_reverts_only_the_users_edits() {
    let mut app = fixture();
    let bridge = fixture();
    let title = Field::Block("title".into());
    app.edit_text(&title, &[TextEdit { range: 9..9, insert: "!".into(), marks: Marks::default() }]).unwrap();
    let agent = bridge.set_mark(&Field::Block("focus".into()), 6..12, Mark::Code, true).unwrap();
    app.apply_update(&agent).unwrap();

    let update = app.undo().expect("something to undo");
    let blocks = app.blocks();
    assert_eq!(text_of(&blocks[0]).text, "Semana 52");
    assert_eq!(text_of(&blocks[1]).spans.len(), 2, "the agent's code mark stays");
    assert!(app.undo().is_none());

    // The undo travels like any other edit.
    bridge.apply_update(&update).unwrap();
    assert_eq!(text_of(&bridge.blocks()[0]).text, "Semana 52");
    assert!(app.redo().is_some());
    assert_eq!(text_of(&app.blocks()[0]).text, "Semana 52!");
}

#[test]
fn a_new_table_can_be_shaped_freely() {
    let doc = fixture();
    doc.insert_block(Some("title"), "table", "t").unwrap();
    doc.insert_column("t", "c3", "Listo", ColumnKind::Text).unwrap();
    doc.set_column_kind("t", "c3", ColumnKind::Checkbox).unwrap();
    doc.rename_column("t", "nombre", "Tarea").unwrap();
    doc.shift_column("t", "c3", -1).unwrap();
    doc.shift_column("t", "nombre", -1).unwrap(); // already first
    doc.delete_column("t", "notas").unwrap();
    doc.set_label("t", "Mudanza").unwrap();
    doc.insert_row("t", "r2").unwrap();
    doc.set_cell_checked("t", "r2", "c3", true).unwrap();
    let blocks = doc.blocks();
    let BlockKind::Table { label, columns, rows, .. } = &blocks[1].kind else { panic!() };
    assert_eq!(label, "Mudanza");
    assert_eq!(columns.iter().map(|c| (c.name.as_str(), c.kind)).collect::<Vec<_>>(), [("Tarea", ColumnKind::Text), ("Listo", ColumnKind::Checkbox)]);
    assert_eq!(rows.iter().map(|r| r.cells[1].text.as_str()).collect::<Vec<_>>(), ["", "x"]);
    assert!(doc.edit_text(&Field::Cell { block: "t".into(), row: "r2".into(), column: "notas".into() }, &[]).is_err());
}
