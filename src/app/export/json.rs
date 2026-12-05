//! json export operations.
//! It owns export transformation and file-output preparation; interactive UI and document lifecycle management belong elsewhere.

use super::*;

pub(in crate::app) fn export_tag_json(
    source: &TagSource,
    entry: &TagEntry,
    output: &Path,
) -> anyhow::Result<String> {
    let tag = read_entry(source, entry)?;
    let value = tag_to_json(&tag, entry);
    let text = serde_json::to_string_pretty(&value)?;
    fs::write(output, text)?;
    Ok(format!("Wrote JSON {}", output.display()))
}

/// Dump every tag under `rel_path` of a loose kit. Read through the kit's own
/// source, which knows its game: a classic (Halo CE, Halo 2) tag cannot be
/// parsed without one.
pub(in crate::app) fn export_loose_folder_json(
    source: &TagSource,
    rel_path: &Path,
    names: &TagNameIndex,
    output: &Path,
) -> anyhow::Result<String> {
    let TagSource::LooseFolder { root, .. } = source else {
        anyhow::bail!("Dump Folder JSON reads a loose folder of tags");
    };
    let entries = scan_folder_subtree_entries(root, rel_path, names)?;
    if entries.is_empty() {
        anyhow::bail!("no tag files found in {}", root.join(rel_path).display());
    }
    export_tag_json_entries(source, &entries, output)
}

pub(in crate::app) fn export_tag_json_entries(
    source: &TagSource,
    entries: &[TagEntry],
    output: &Path,
) -> anyhow::Result<String> {
    fs::create_dir_all(output)?;
    export_each(entries, |entry| {
        let path = output.join(tag_json_relative_path(entry));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tag = read_entry(source, entry)?;
        let value = tag_to_json(&tag, entry);
        fs::write(&path, serde_json::to_string_pretty(&value)?)?;
        Ok(1)
    })
    .finish(
        "no tag files found",
        "failed to dump folder JSON",
        |written, _| format!("Wrote {written} JSON tag file(s) to {}", output.display()),
    )
}

pub(in crate::app) fn tag_to_json(tag: &TagFile, entry: &TagEntry) -> Value {
    json!({
        "path": entry.display_path,
        "group": format_group_tag(tag.group().tag),
        "group_name": entry.group_name,
        "version": tag.group().version,
        "endian": match tag.endian {
            Endian::Le => "LE",
            Endian::Be => "BE",
        },
        "fields": struct_to_json(tag.root()),
    })
}

pub(in crate::app) fn struct_to_json(tag_struct: TagStruct<'_>) -> Value {
    Value::Array(tag_struct.fields().map(field_to_json).collect())
}

pub(in crate::app) fn field_to_json(field: TagField<'_>) -> Value {
    if let Some(value) = field.value() {
        return json!({
            "name": clean_field_name(field.name()),
            "type": field.type_name(),
            "value": field_value_to_json(&value),
        });
    }
    if let Some(block) = field.as_block() {
        let elements = block.iter().map(struct_to_json).collect::<Vec<_>>();
        return json!({
            "name": clean_field_name(field.name()),
            "type": "block",
            "count": block.len(),
            "elements": elements,
        });
    }
    if let Some(array) = field.as_array() {
        let elements = array.iter().map(struct_to_json).collect::<Vec<_>>();
        return json!({
            "name": clean_field_name(field.name()),
            "type": "array",
            "count": array.len(),
            "elements": elements,
        });
    }
    if let Some(nested) = field.as_struct() {
        return json!({
            "name": clean_field_name(field.name()),
            "type": "struct",
            "fields": struct_to_json(nested),
        });
    }
    if let Some(resource) = field.as_resource() {
        return json!({
            "name": clean_field_name(field.name()),
            "type": "pageable_resource",
            "kind": format!("{:?}", resource.kind()),
            "inline_bytes": resource.inline_bytes().len(),
            "exploded_payload_bytes": resource.exploded_payload().map(|payload| payload.len()),
            "xsync_payload_bytes": resource.xsync_payload().map(|payload| payload.len()),
            "header": resource.as_struct().map(struct_to_json),
        });
    }
    json!({
        "name": clean_field_name(field.name()),
        "type": field.type_name(),
    })
}

/// A field's value as JSON, by the engine's one rendering of every value
/// kind: reals as numbers, vectors, colors and bounds as objects.
///
/// Enum and flag option names are given as the editors show them: the
/// definitions spell them with markup (`#help`, `!`, `{alias}`), which field
/// names already have stripped here.
pub(in crate::app) fn field_value_to_json(value: &TagFieldData) -> Value {
    let mut json = value.to_json();
    let shown = |name: &mut Value| {
        if let Some(text) = name.as_str() {
            *name = Value::String(blam_tags::option_display_name(text).into_owned());
        }
    };
    match value {
        TagFieldData::CharEnum { .. } | TagFieldData::ShortEnum { .. } | TagFieldData::LongEnum { .. } => {
            if let Some(name) = json.get_mut("name") {
                shown(name);
            }
        }
        TagFieldData::ByteFlags { .. } | TagFieldData::WordFlags { .. } | TagFieldData::LongFlags { .. } => {
            if let Some(Value::Array(set)) = json.get_mut("set") {
                set.iter_mut().for_each(shown);
            }
        }
        _ => {}
    }
    json
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn h2_render_model_import_info_resolves_from_root_block() {
        let mut tag = TagFile::new(test_definition_path("halo2_mcc/render_model.json")).unwrap();
        {
            let mut root = tag.root_mut();
            let mut import_info_field = root.field_path_mut("import info").unwrap();
            let mut import_info = import_info_field.as_block_mut().unwrap();
            import_info.add_element();
        }

        let root = tag.root();
        let import_info = resolve_import_info_struct(&tag, root).expect("root import info block");

        assert!(import_info.field("files").is_some());
    }

    #[test]
    fn option_names_dump_without_their_markup() {
        let value = TagFieldData::ShortEnum { value: 1, name: Some("second#the help text".to_owned()) };
        assert_eq!(field_value_to_json(&value)["name"], json!("second"));
        let flags = TagFieldData::WordFlags { value: 1, names: vec![(0, "first!".to_owned())] };
        assert_eq!(field_value_to_json(&flags)["set"], json!(["first"]));
    }

    /// Dump Tag JSON writes reals and composites as JSON numbers and
    /// objects, not as the Debug text of the value.
    #[test]
    fn reals_and_vectors_dump_as_numbers_not_debug_text() {
        assert_eq!(field_value_to_json(&TagFieldData::Real(0.5)), json!(0.5));
        assert_eq!(
            field_value_to_json(&TagFieldData::RealVector3d(blam_tags::math::RealVector3d {
                i: 0.0,
                j: 1.0,
                k: 0.0,
            })),
            json!({ "i": 0.0, "j": 1.0, "k": 0.0 })
        );
    }

    /// A classic tag parses only against its game's profile, so a folder
    /// of a Halo 2 kit dumps through the kit's own source and writes JSON.
    /// `BLAM_TEST_H2EK` to the kit's tags folder.
    #[test]
    fn a_halo_2_kit_folder_dumps_its_tags_to_json() {
        let kit = crate::core::test_kits::h2ek_tags();
        let tag = kit.join("globals").join("collision.damage_effect");
        if !tag.is_file() {
            eprintln!("skipped: set BLAM_TEST_H2EK to a Halo 2 editing kit's tags folder");
            return;
        }
        let root = crate::core::test_kits::unique_temp_dir("h2_folder_json");
        std::fs::create_dir_all(root.join("globals")).unwrap();
        std::fs::copy(&tag, root.join("globals").join("collision.damage_effect")).unwrap();
        let output = root.join("out");
        let source = TagSource::LooseFolder {
            root: root.clone(),
            game: Some(crate::core::game::GameId::Halo2),
            definitions_root: crate::core::bundled::locate_definitions_root(),
        };
        let status = export_loose_folder_json(
            &source,
            Path::new("globals"),
            &TagNameIndex::load_game(&crate::core::bundled::locate_definitions_root(), crate::core::game::GameId::Halo2)
                .expect("the bundled Halo 2 names"),
            &output,
        )
        .unwrap();
        assert!(status.starts_with("Wrote 1 JSON"), "{status}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
