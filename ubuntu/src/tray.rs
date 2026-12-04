use crate::{locale, Event};
use futures::StreamExt;
use std::{
    collections::HashMap,
    sync::{mpsc::Sender, Arc, Mutex},
};
use zbus::{
    object_server::SignalEmitter,
    zvariant::{ObjectPath, OwnedValue, Value},
};

const ITEM: &str = "/StatusNotifierItem";
const MENU: &str = "/MenuBar";

#[derive(Clone)]
pub struct Shared {
    pub label: String,
    pub language: &'static str,
}

pub type TrayState = Arc<Mutex<Shared>>;

struct Item {
    state: TrayState,
    events: Sender<Event>,
}

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    #[zbus(property, name = "Id")]
    fn id(&self) -> &str {
        "meternest"
    }
    #[zbus(property)]
    fn title(&self) -> &str {
        "MeterNest"
    }
    #[zbus(property)]
    fn category(&self) -> &str {
        "ApplicationStatus"
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "Active"
    }
    #[zbus(property)]
    fn icon_name(&self) -> &str {
        "meternest"
    }
    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn menu(&self) -> ObjectPath<'static> {
        ObjectPath::from_static_str_unchecked(MENU)
    }
    #[zbus(property, name = "XAyatanaLabel")]
    fn label(&self) -> String {
        self.state.lock().unwrap().label.clone()
    }
    #[zbus(property, name = "XAyatanaLabelGuide")]
    fn label_guide(&self) -> &str {
        "100%"
    }

    fn activate(&self, x: i32, y: i32) {
        let _ = self.events.send(Event::TogglePanel { x, y });
    }

    #[zbus(signal, name = "XAyatanaNewLabel")]
    async fn ayatana_new_label(
        emitter: &SignalEmitter<'_>,
        label: &str,
        guide: &str,
    ) -> zbus::Result<()>;
}

struct Menu {
    state: TrayState,
    events: Sender<Event>,
}

type Properties = HashMap<String, OwnedValue>;
type Layout = (i32, Properties, Vec<OwnedValue>);

impl Menu {
    fn props(&self, id: i32, wanted: &[String]) -> Properties {
        let entry = if id == 0 {
            ("children-display", "submenu")
        } else {
            let language = self.state.lock().unwrap().language;
            let label = match id {
                1 => "额度速览",
                2 => "刷新数据",
                3 => "设置",
                4 => "退出",
                _ => return Properties::new(),
            };
            ("label", locale::text(language, label))
        };
        if !wanted.is_empty() && !wanted.iter().any(|key| key == entry.0) {
            return Properties::new();
        }
        HashMap::from([(
            entry.0.into(),
            OwnedValue::try_from(Value::from(entry.1)).unwrap(),
        )])
    }
}

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl Menu {
    #[zbus(property)]
    fn version(&self) -> u32 {
        4
    }
    #[zbus(property)]
    fn text_direction(&self) -> &str {
        "ltr"
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }

    fn get_layout(
        &self,
        parent_id: i32,
        recursion_depth: i32,
        property_names: Vec<String>,
    ) -> (u32, Layout) {
        let children = if parent_id == 0 && recursion_depth != 0 {
            (1..=4)
                .map(|id| {
                    let layout: Layout = (id, self.props(id, &property_names), Vec::new());
                    OwnedValue::try_from(Value::new(layout)).unwrap()
                })
                .collect()
        } else {
            Vec::new()
        };
        (
            0,
            (parent_id, self.props(parent_id, &property_names), children),
        )
    }

    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        property_names: Vec<String>,
    ) -> Vec<(i32, Properties)> {
        ids.into_iter()
            .map(|id| (id, self.props(id, &property_names)))
            .collect()
    }

    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    fn event(&self, id: i32, event_id: &str, _data: Value<'_>, _timestamp: u32) {
        if event_id != "clicked" {
            return;
        }
        let action = match id {
            1 => Event::ShowPanel,
            2 => Event::Refresh,
            3 => Event::Settings,
            4 => Event::Quit,
            _ => return,
        };
        let _ = self.events.send(action);
    }

    #[zbus(signal)]
    async fn layout_updated(
        emitter: &SignalEmitter<'_>,
        revision: u32,
        parent: i32,
    ) -> zbus::Result<()>;
}

pub async fn run(state: TrayState, events: Sender<Event>) -> zbus::Result<()> {
    let connection = zbus::connection::Builder::session()?
        .name("com.meternest.StatusNotifier")?
        .serve_at(
            ITEM,
            Item {
                state: state.clone(),
                events: events.clone(),
            },
        )?
        .serve_at(
            MENU,
            Menu {
                state: state.clone(),
                events,
            },
        )?
        .build()
        .await?;
    let item = connection
        .object_server()
        .interface::<_, Item>(ITEM)
        .await?;
    let menu = connection
        .object_server()
        .interface::<_, Menu>(MENU)
        .await?;
    let watcher = zbus::Proxy::new(
        &connection,
        "org.kde.StatusNotifierWatcher",
        "/StatusNotifierWatcher",
        "org.kde.StatusNotifierWatcher",
    )
    .await?;
    let dbus = zbus::fdo::DBusProxy::new(&connection).await?;
    let mut watcher_changes = dbus
        .receive_name_owner_changed_with_args(&[(0, "org.kde.StatusNotifierWatcher")])
        .await?;
    let mut previous: Option<Shared> = None;
    let mut registered_owner = None;
    let mut revision = 0;
    loop {
        let owner = dbus
            .get_name_owner("org.kde.StatusNotifierWatcher".try_into()?)
            .await
            .ok();
        if owner != registered_owner {
            registered_owner = match owner {
                Some(owner)
                    if watcher
                        .call::<_, _, ()>("RegisterStatusNotifierItem", &(ITEM,))
                        .await
                        .is_ok() =>
                {
                    Some(owner)
                }
                _ => None,
            };
        }
        let next = state.lock().unwrap().clone();
        if previous.as_ref().is_none_or(|old| old.label != next.label) {
            let _ = item
                .get()
                .await
                .x_ayatana_label_changed(item.signal_emitter())
                .await;
            let _ = Item::ayatana_new_label(item.signal_emitter(), &next.label, "100%").await;
        }
        if previous
            .as_ref()
            .is_none_or(|old| old.language != next.language)
        {
            revision += 1;
            let _ = Menu::layout_updated(menu.signal_emitter(), revision, 0).await;
        }
        previous = Some(next);
        if matches!(
            tokio::time::timeout(
                std::time::Duration::from_millis(750),
                watcher_changes.next()
            )
            .await,
            Ok(None)
        ) {
            return Ok(());
        }
    }
}
