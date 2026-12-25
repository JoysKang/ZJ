//! Tab order in a headless window on a temporary folder.

use super::editor_area::TabKey;
use super::test_support::{open, settle};
use super::*;
#[allow(unused_imports)]
use core::prelude::v1::test;
use gpui_kit::TestAppContext;

/// A saved (dragged) position wins; the restored rank only breaks ties between unplaced tabs.
#[gpui_kit::test]
async fn saved_tab_order_comes_first_and_restored_rank_breaks_ties(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = std::env::temp_dir().join(format!("zj-tab-order-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let (a, b, c) = (root.join("a.txt"), root.join("b.txt"), root.join("c.txt"));
    for path in [&a, &b, &c] {
        std::fs::write(path, "text\n").unwrap();
    }
    let (window, this) = open(cx, root.clone());
    for (count, path) in [&a, &b, &c].into_iter().enumerate() {
        cx.update_window(window.into(), |_, window, cx| {
            this.update(cx, |p, cx| {
                p.open_file(path.clone(), Some(root.clone()), window, cx)
            });
        })
        .unwrap();
        settle(cx, Some(window), |cx| {
            this.read_with(cx, |p, _| p.documents.len() == count + 1)
        });
    }
    let order: Vec<PathBuf> = this.update(cx, |p, _| {
        // c was dragged to the front; a and b were restored in b-then-a order.
        p.tabs.order = vec![TabKey::File(c.clone())];
        p.tab_order = vec![b.clone(), a.clone()];
        p.tab_specs()
            .iter()
            .filter_map(|spec| match spec.pane {
                Pane::Document(id) => p.document(id).map(|doc| doc.path.clone()),
                _ => None,
            })
            .collect()
    });
    assert_eq!(order, vec![c, b, a]);
    let _ = std::fs::remove_dir_all(root);
}
