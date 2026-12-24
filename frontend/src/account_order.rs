use super::*;
use crate::i18n::tr;
use serde_json::Value;

pub fn sorted<'a>(list: &El, accounts: &'a [Value]) -> Vec<&'a Value> {
    sorted_by_id(&list.id(), accounts)
}

pub fn sorted_by_id<'a>(list_id: &str, accounts: &'a [Value]) -> Vec<&'a Value> {
    let order = stored(list_id);
    let mut rows: Vec<_> = accounts.iter().collect();
    rows.sort_by_key(|row| {
        order
            .iter()
            .position(|id| id == str_val(&row["id"]))
            .unwrap_or(usize::MAX)
    });
    rows
}

fn stored(list_id: &str) -> Vec<String> {
    window()
        .local_storage()
        .ok()
        .flatten()
        .and_then(|storage| storage.get_item(&format!("meternest-account-order:{list_id}")).ok().flatten())
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn sync_codex(order: &[String]) {
    send("meternest_codex_account_order", json!({"ids":order}));
}

fn save(list: &El) {
    let order: Vec<_> = children(list, "[data-sort-account]")
        .iter()
        .map(|row| get_attr(row, "data-sort-account"))
        .collect();
    if let Ok(Some(storage)) = window().local_storage() {
        let _ = storage.set_item(&format!("meternest-account-order:{}", list.id()), &json!(order).to_string());
    }
    if list.id() == "saved-codex-accounts" {
        sync_codex(&order);
    }
}

struct Drag {
    list: El,
    row: El,
    next: Option<web_sys::Node>,
    pointer: i32,
    start_y: i32,
    last_y: i32,
    preview: Option<El>,
}

thread_local! {
    static DRAG: std::cell::RefCell<Option<Drag>> = const { std::cell::RefCell::new(None) };
}

pub fn attach(list: &El, row: &El, account: &str) {
    attr(row, "data-sort-account", account);
    let handle = el("button", "account-drag-handle", "⠿");
    attr(&handle, "type", "button");
    attr(&handle, "aria-label", tr!("拖动排序"));
    attr(&handle, "title", tr!("拖动排序"));
    let _ = row.prepend_with_node_1(&handle);

    let list = list.clone();
    let row = row.clone();
    on(&handle, "pointerdown", move |event| {
        let Some(pointer) = event.dyn_ref::<web_sys::PointerEvent>() else {
            return;
        };
        if pointer.button() != 0 || DRAG.with_borrow(Option::is_some) {
            return;
        }
        event.prevent_default();
        DRAG.replace(Some(Drag {
            list: list.clone(),
            row: row.clone(),
            next: row.next_sibling(),
            pointer: pointer.pointer_id(),
            start_y: pointer.client_y(),
            last_y: pointer.client_y(),
            preview: None,
        }));
    });
}

fn finish(commit: bool) {
    let Some(drag) = DRAG.take() else { return };
    let Some(preview) = drag.preview else { return };
    preview.remove();
    class(&drag.row, "account-drag-placeholder", false);
    if !drag.row.is_connected() {
        return;
    }
    if commit {
        save(&drag.list);
    } else {
        let _ = drag.list.insert_before(&drag.row, drag.next.as_ref());
    }
}

pub fn start() {
    sync_codex(&stored("saved-codex-accounts"));
    on(&document(), "pointermove", |event| {
        let Some(pointer) = event.dyn_ref::<web_sys::PointerEvent>() else {
            return;
        };
        DRAG.with_borrow_mut(|state| {
            let Some(drag) = state
                .as_mut()
                .filter(|drag| drag.pointer == pointer.pointer_id())
            else {
                return;
            };
            if !drag.row.is_connected() {
                if let Some(preview) = drag.preview.take() {
                    preview.remove();
                }
                return;
            }
            let delta = pointer.client_y() - drag.start_y;
            if drag.preview.is_none() {
                if delta.abs() < 4 {
                    return;
                }
                let Ok(node) = drag.row.clone_node_with_deep(true) else {
                    return;
                };
                let preview: El = node.unchecked_into();
                let bounds = drag.row.get_bounding_client_rect();
                class(&preview, "account-drag-preview", true);
                attr(&preview, "aria-hidden", "true");
                let style = preview.style();
                let _ = style.set_property("top", &format!("{}px", bounds.top()));
                let _ = style.set_property("left", &format!("{}px", bounds.left()));
                let _ = style.set_property("width", &format!("{}px", bounds.width()));
                append(&body(), &[preview.clone()]);
                class(&drag.row, "account-drag-placeholder", true);
                drag.preview = Some(preview);
            }
            event.prevent_default();
            let preview = drag.preview.as_ref().unwrap();
            let _ = preview
                .style()
                .set_property("transform", &format!("translateY({delta}px)"));
            let y = pointer.client_y();
            let direction = y.cmp(&drag.last_y);
            drag.last_y = y;

            let bounds = preview.get_bounding_client_rect();
            let rows = children(&drag.list, "[data-sort-account]");
            let Some(current) = rows.iter().position(|row| row == &drag.row) else {
                return;
            };
            // Compare the vertical overlap against the target row's height.
            // Only look in the direction of movement so a displaced row
            // cannot immediately pull the placeholder back.
            let target = rows.iter().enumerate().find(|(index, row)| {
                if index.cmp(&current) != direction || *index == current {
                    return false;
                }
                let target = row.get_bounding_client_rect();
                let overlap = bounds.bottom().min(target.bottom()) - bounds.top().max(target.top());
                overlap > target.height() / 2.0
            });
            if let Some((index, _)) = target {
                let anchor = rows.get(if index > current { index + 1 } else { index });
                let _ = drag
                    .list
                    .insert_before(&drag.row, anchor.map(|row| row.as_ref()));
            }
        });
    });
    for (name, commit) in [("pointerup", true), ("pointercancel", false)] {
        on(&document(), name, move |event| {
            if event
                .dyn_ref::<web_sys::PointerEvent>()
                .is_some_and(|pointer| {
                    DRAG.with_borrow(|state| {
                        state
                            .as_ref()
                            .is_some_and(|drag| drag.pointer == pointer.pointer_id())
                    })
                })
            {
                finish(commit);
            }
        });
    }
    on(&window(), "blur", |_| finish(false));
}
