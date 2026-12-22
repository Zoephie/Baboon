//! Animation playback of an opened object: the clip picked is read and decoded
//! off the UI thread. How far it plays is `frame::object_feed`'s, posing with
//! it is the object states'.

mod worker;
pub(in crate::app::model_preview) use worker::decode_picked_clip;
