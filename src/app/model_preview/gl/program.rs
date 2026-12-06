//! A linked program and where its uniforms landed, each looked up once.

use std::cell::RefCell;
use std::collections::HashMap;

use eframe::glow::{self, HasContext};

/// A linked program. Uniforms are looked up by name the first time each is
/// asked for: a translated shader declares a different handful each.
pub(in crate::app::model_preview) struct Linked {
    pub(in crate::app::model_preview) program: glow::NativeProgram,
    locations: RefCell<HashMap<String, Option<glow::NativeUniformLocation>>>,
    /// [`Self::indexed_location`]'s answers, by table and then index: an
    /// outer `None` not yet asked.
    indexed: RefCell<[Vec<Option<Option<glow::NativeUniformLocation>>>; LocationTable::COUNT]>,
}

/// A family of uniforms a pass names by number (a DX9 sampler `s{n}`, a
/// constant register `c{n}`), each looked up once by index, so a draw that
/// sets them every frame builds no name to find one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::model_preview) enum LocationTable {
    Sampler,
    Constant,
}

impl LocationTable {
    const COUNT: usize = 2;

    fn index(self) -> usize {
        match self {
            Self::Sampler => 0,
            Self::Constant => 1,
        }
    }
}

impl Linked {
    pub(in crate::app::model_preview) fn new(program: glow::NativeProgram) -> Self {
        Self {
            program,
            locations: RefCell::default(),
            indexed: RefCell::default(),
        }
    }

    /// Where `table`'s uniform `index` landed: what `find` answers the
    /// first time it is asked (building whatever names it looks up), the
    /// kept answer after.
    ///
    /// # Safety
    ///
    /// The context the program was linked in must be current on this thread.
    pub(in crate::app::model_preview) unsafe fn indexed_location(
        &self,
        gl: &glow::Context,
        table: LocationTable,
        index: usize,
        find: impl FnOnce(&glow::Context, glow::NativeProgram) -> Option<glow::NativeUniformLocation>,
    ) -> Option<glow::NativeUniformLocation> {
        if let Some(Some(found)) = self.indexed.borrow()[table.index()].get(index) {
            return *found;
        }
        let found = find(gl, self.program);
        let mut indexed = self.indexed.borrow_mut();
        let row = &mut indexed[table.index()];
        if row.len() <= index {
            row.resize(index + 1, None);
        }
        row[index] = Some(found);
        found
    }

    /// Where uniform `name` landed, or none where the program has none.
    ///
    /// # Safety
    ///
    /// The context the program was linked in must be current on this thread.
    pub(in crate::app::model_preview) unsafe fn location(
        &self,
        gl: &glow::Context,
        name: &str,
    ) -> Option<glow::NativeUniformLocation> {
        if let Some(found) = self.locations.borrow().get(name) {
            return *found;
        }
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        let found = unsafe { gl.get_uniform_location(self.program, name) };
        self.locations.borrow_mut().insert(name.to_owned(), found);
        found
    }
}

#[cfg(all(test, target_os = "macos"))]
mod gl_tests {
    use crate::app::model_preview::harness::gl::headless_gl;
    use eframe::glow::{self, HasContext as _};

    /// [`Linked`](crate::app::model_preview::gl::program::Linked) finds a uniform the program
    /// has, answers none for one it lacks, and asks GL once for each.
    #[test]
    fn a_linked_program_looks_each_uniform_up_once() {
        use crate::app::model_preview::gl::link::link;
        use crate::app::model_preview::gl::program::Linked;
        const VERTEX: &str =
            "#version 410\nvoid main() { gl_Position = vec4(0.0, 0.0, 0.0, 1.0); }\n";
        const FRAGMENT: &str =
            "#version 410\nuniform vec4 tint;\nout vec4 colour;\nvoid main() { colour = tint; }\n";
        let gl = headless_gl();
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            let linked = Linked::new(
                link(
                    &gl,
                    &[
                        (glow::VERTEX_SHADER, VERTEX),
                        (glow::FRAGMENT_SHADER, FRAGMENT),
                    ],
                    &[],
                )
                .unwrap(),
            );
            let tint = linked.location(&gl, "tint");
            assert!(tint.is_some());
            assert_eq!(linked.location(&gl, "missing"), None);
            // Deleted, the program has no uniforms left to find: only the cache answers.
            gl.delete_program(linked.program);
            assert_eq!(
                linked.location(&gl, "tint"),
                tint,
                "the first answer is kept"
            );
            assert_eq!(linked.location(&gl, "missing"), None);
        }
    }

    /// An indexed uniform is found by `find` once, and its answer kept, a
    /// missing one too; each table keeps its own (WP14b-06).
    #[test]
    fn an_indexed_uniform_is_found_once() {
        use crate::app::model_preview::gl::link::link;
        use crate::app::model_preview::gl::program::{Linked, LocationTable};
        const VERTEX: &str =
            "#version 410\nvoid main() { gl_Position = vec4(0.0, 0.0, 0.0, 1.0); }\n";
        const FRAGMENT: &str =
            "#version 410\nuniform vec4 c3;\nout vec4 colour;\nvoid main() { colour = c3; }\n";
        let gl = headless_gl();
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            let linked = Linked::new(
                link(
                    &gl,
                    &[
                        (glow::VERTEX_SHADER, VERTEX),
                        (glow::FRAGMENT_SHADER, FRAGMENT),
                    ],
                    &[],
                )
                .unwrap(),
            );
            let finds = &std::cell::Cell::new(0);
            let find = |register: usize| {
                move |gl: &glow::Context, program| {
                    finds.set(finds.get() + 1);
                    gl.get_uniform_location(program, &format!("c{register}"))
                }
            };
            let c3 = linked.indexed_location(&gl, LocationTable::Constant, 3, find(3));
            assert!(c3.is_some());
            assert_eq!(linked.indexed_location(&gl, LocationTable::Constant, 3, find(3)), c3);
            assert_eq!(linked.indexed_location(&gl, LocationTable::Constant, 1, find(1)), None);
            assert_eq!(linked.indexed_location(&gl, LocationTable::Constant, 1, find(1)), None);
            assert_eq!(finds.get(), 2, "each index is found once, a missing one too");
            assert_eq!(linked.indexed_location(&gl, LocationTable::Sampler, 3, find(9)), None);
            assert_eq!(finds.get(), 3, "the sampler table is its own");
            gl.delete_program(linked.program);
        }
    }
}
