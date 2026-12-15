//! The names every `app` module sees through `use super::*`.
//!
//! `app/mod.rs` glob-imports this list and every child module reaches it
//! through its own `use super::*`. Listed here, rather than imported by
//! `app/mod.rs` for its children, so the root module's own imports are only
//! the app modules it declares. `std::process::Command` is deliberately not
//! here: `context::Command` is the app's command type, and the modules that
//! spawn processes import std's by name.

pub(in crate::app) use std::collections::{HashMap, HashSet};
pub(in crate::app) use std::fs;
pub(in crate::app) use std::path::{Path, PathBuf};
pub(in crate::app) use std::rc::Rc;

pub(in crate::app) use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc::{self, Receiver, Sender},
};

pub(in crate::app) use blam_tags::bitmap::decode::decode_to_rgba8;
pub(in crate::app) use blam_tags::paths::{
    contained_path, derive_tags_root, group_tag_to_extension, resolve_tag_path, tag_ref_path,
    UnsafePath,
};
pub(in crate::app) use blam_tags::render_method::{
    GlobalRenderMethodFlags, Halo2ShaderAnimationType, RenderMethod, RenderMethodAnimatedParameter,
    RenderMethodAnimatedParameterType, RenderMethodDefinition, RenderMethodOption,
    RenderMethodOptionParameter, RenderMethodParameter, RenderMethodParameterType,
    compile_real_constant,
};
pub(in crate::app) use blam_tags::{
    AssFile, Bitmap, BlobFunction, ColorGraphType, CurvePointMode, CurveSegmentType, Endian,
    FoundationMasterType as EngineMasterType, FunctionEncoding, FunctionCurve, FunctionFlags,
    FunctionType, H2Function, JmsFile, RenderModel, SchemaEnum, StringIdData,
    TagBlock, TagField, TagFieldData, TagFieldType, TagFile, TagFunction, TagFunctionEditor,
    TagReferenceData, TagResource, TagResourceKind, TagStruct, format_group_tag,
    parse_group_tag,
};
pub(in crate::app) use eframe::egui::{
    self, Align2, Color32, FontData, FontDefinitions, FontFamily, FontId, Frame, RichText,
    Sense, Stroke, TextStyle, Ui, Vec2,
};
pub(in crate::app) use super::ui_kit::scroll::KeyboardScrollArea as ScrollArea;
pub(in crate::app) use serde_json::{Value, json};

pub(in crate::app) use crate::core::bundled::{
    definitions_missing_message, locate_definitions_root, locate_help_docs_root,
};
pub(in crate::app) use crate::core::tag_path;
pub(in crate::app) use crate::core::tag_key::{file_entry_key, file_key_path, key_label, new_tag_entry_key};
pub(in crate::app) use crate::core::game::{GameFacts, GameId, game_for_launch_flag, game_for_saved_id};
pub(in crate::app) use crate::core::format::{TagNameIndex, format_value, group_label};
pub(in crate::app) use crate::core::process::background_command;
pub(in crate::app) use crate::core::source::{
    DependencyRef, EkFolderAlias, EntryIndexRefresh, KitLayout, LoadedSourceData,
    NewContainerTemplate, ReverseDependencyIndex, TagEntry, TagEntryLocation,
    TagSource, TagTree, TagTreeNode, load_editing_kit_layout, load_folder,
    load_folder_node_entries, load_iostore_container, load_iostore_container_set,
    load_monolithic_blob_index, load_single_file, loose_file_entry, read_entry, read_entry_stamped,
    resolve_folder_root, scan_folder_subtree_entries, scan_folder_subtree_entries_with_progress,
};

pub(in crate::app) use crate::core::document::journal::*;
pub(in crate::app) use crate::core::document::ops::*;
pub(in crate::app) use crate::core::document::TagDocument;
pub(in crate::app) use blam_tags::tag_files::tag_files_sync::{TagFileCheck, TagFileStamp};
#[cfg(test)]
pub(in crate::app) use crate::core::document::Dirty;
pub(in crate::app) use crate::core::keywords::*;
