pub fn is_text_node(node: u64) -> bool {
    matches!(
        node,
        crate::NODE_LIBRARY_SEARCH
            | crate::NODE_DISCOVER_SEARCH
            | crate::NODE_SIDEBAR_SEARCH
            | crate::NODE_SETTINGS_SEARCH
            | crate::NODE_SETTINGS_ADDON_URL
            | crate::NODE_SETTINGS_PLUGIN_URL
            | crate::NODE_SETTINGS_STREAMKIT_ADDON_URL
            | crate::NODE_SETTINGS_WATCH_CODE
            | crate::NODE_REPORT_TITLE
            | crate::NODE_ADDON_EDIT_NAME
            | crate::NODE_REPORT_BODY
    ) || crate::poster_field(node).is_some()
        || crate::server_input(node).is_some()
        || crate::badge_input(node).is_some()
        || crate::plugin_config_input(node).is_some()
}
