//! Android has no system-wide shortcuts: the service never starts, and noxx carries on
//! without it (as on Wayland).

use std::collections::BTreeMap;

use super::SystemEvent;

pub(crate) struct HotkeyService;

impl HotkeyService {
    pub fn start(_events: flume::Sender<SystemEvent>) -> Result<Self, String> {
        Err("system-wide shortcuts are not available on Android".into())
    }

    pub fn set(&self, map: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        map.keys().map(|k| (k.clone(), "not available on Android".into())).collect()
    }
}
