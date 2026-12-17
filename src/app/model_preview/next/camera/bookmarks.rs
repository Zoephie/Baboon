//! Camera bookmarks: views the user saved in a scenario tab, to jump back
//! to. A Baboon extra (plan §1.4): Sapien's own saved views are the
//! scenario's camera points, which are tag data (C10). Owned by P1-B.
//!
//! Kept per tab in the viewport's state, so a zone-set switch (a reload of
//! the same tab) keeps them; they are not written to the tag.

use blam_tags::math::RealPoint3d;

use blam_sim::camera::flying_camera::FlyingCamera;

/// One saved view: where the camera stood and where it looked.
#[derive(Clone, Debug, PartialEq)]
pub struct Bookmark {
    pub name: String,
    pub position: RealPoint3d,
    pub yaw: f32,
    pub pitch: f32,
}

/// A tab's bookmarks, in the order they were made.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bookmarks {
    pub items: Vec<Bookmark>,
    /// The number the next default name takes.
    next: u32,
}

impl Bookmarks {
    /// Save `camera`'s view as "View N"; its index.
    pub fn add(&mut self, camera: &FlyingCamera) -> usize {
        self.next += 1;
        self.items.push(Bookmark { name: format!("View {}", self.next), position: camera.position, yaw: camera.yaw, pitch: camera.pitch });
        self.items.len() - 1
    }

    /// Put `camera` at bookmark `index`'s view, keeping its speed and lens.
    /// Whether there was one.
    pub fn apply(&self, index: usize, camera: &mut FlyingCamera) -> bool {
        let Some(bookmark) = self.items.get(index) else { return false };
        camera.position = bookmark.position;
        camera.yaw = bookmark.yaw;
        camera.pitch = bookmark.pitch;
        true
    }

    /// Save `camera`'s view over bookmark `index` (its name kept).
    pub fn update(&mut self, index: usize, camera: &FlyingCamera) {
        if let Some(bookmark) = self.items.get_mut(index) {
            bookmark.position = camera.position;
            bookmark.yaw = camera.yaw;
            bookmark.pitch = camera.pitch;
        }
    }

    pub fn rename(&mut self, index: usize, name: &str) {
        if let Some(bookmark) = self.items.get_mut(index) {
            name.trim().clone_into(&mut bookmark.name);
        }
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.items.len() {
            self.items.remove(index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bookmark_restores_the_view_and_keeps_the_speed() {
        let mut bookmarks = Bookmarks::default();
        let saved = FlyingCamera { position: RealPoint3d { x: 1.0, y: 2.0, z: 3.0 }, yaw: 0.5, pitch: -0.2, fov_y: 1.0, speed: 4.0 };
        let index = bookmarks.add(&saved);
        assert_eq!(bookmarks.items[index].name, "View 1");
        let mut camera = FlyingCamera { position: RealPoint3d::default(), yaw: 2.0, pitch: 0.3, fov_y: 1.0, speed: 9.0 };
        assert!(bookmarks.apply(index, &mut camera));
        assert_eq!((camera.position, camera.yaw, camera.pitch, camera.speed), (saved.position, 0.5, -0.2, 9.0));
        // Control: an index past the end changes nothing.
        let before = camera;
        assert!(!bookmarks.apply(5, &mut camera));
        assert_eq!(camera, before);
    }

    #[test]
    fn names_count_on_after_a_removal() {
        let mut bookmarks = Bookmarks::default();
        let camera = FlyingCamera::default();
        bookmarks.add(&camera);
        bookmarks.add(&camera);
        bookmarks.remove(0);
        bookmarks.add(&camera);
        let names: Vec<_> = bookmarks.items.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["View 2", "View 3"], "no two bookmarks share a default name");
        bookmarks.rename(0, "  Tower top ");
        assert_eq!(bookmarks.items[0].name, "Tower top");
    }
}
