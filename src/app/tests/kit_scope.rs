use super::*;

// Compare Tags is about one kit's tag. With that kit closed it used to fall
// back to the focused kit and compare whatever that kit had under the key.

#[test]
fn closing_its_kit_closes_compare_tags() {
    let kit = LooseKit::new("compare-closed-kit", "halo3_mcc");
    kit.write_mcc("objects\\weapons\\rifle\\assault_rifle", "biped", |_| {});
    let mut h = Harness::new();
    kit.install(&mut h.app);
    let compared = h.app.model.kits[0].id;
    h.app.dialogs.open(TagDiffState::new(compared, kit.key("objects\\weapons\\rifle\\assault_rifle.biped"), TagCompareSource::OpenTag));
    h.idle(2);
    assert!(h.app.dialogs.get::<TagDiffState>().is_some(), "open while its kit is");
    h.app.add_kit();
    h.app.remove_kit(compared);
    h.idle(2);
    assert!(h.app.dialogs.get::<TagDiffState>().is_none());
}

#[test]
fn closing_its_kit_closes_the_folder_dialog() {
    let kit = LooseKit::new("container-folder-closed-kit", "halo3_mcc");
    std::fs::create_dir_all(kit.path("objects")).unwrap();
    let mut h = Harness::new();
    kit.install(&mut h.app);
    let owner = h.app.model.kits[0].id;
    h.app.dialogs.open(ContainerFolderDialog {
        kit: owner,
        parent_rel: Some("objects".to_owned()),
        renaming: None,
        name_input: "smoke".to_owned(),
        focus_input: true,
        error: None,
    });
    h.idle(2);
    assert!(h.app.dialogs.get::<ContainerFolderDialog>().is_some(), "open while its kit is");
    h.app.add_kit();
    h.app.remove_kit(owner);
    h.idle(2);
    assert!(h.app.dialogs.get::<ContainerFolderDialog>().is_none());
}
