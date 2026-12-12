// Lamzu Stream Deck Property Inspector
//
// One inspector for all actions; the sections shown depend on the action
// UUID. Profiles and DPI stages come from the plugin, which gets them from
// the lamzud agent (the inspector never talks to the mouse).

const ACTIONS = {
    'io.github.denzonl.lamzuctl.profile': 'profile',
    'io.github.denzonl.lamzuctl.dpi': 'dpi',
    'io.github.denzonl.lamzuctl.status': 'status',
    'io.github.denzonl.lamzuctl.action': 'legacy',
};
const HEADINGS = {
    profile: 'Lamzu Profile',
    dpi: 'Lamzu DPI',
    status: 'Lamzu Status',
    legacy: 'Lamzu Mouse Control',
};
// Until the agent reports the real numbers
const DEFAULT_PROFILES = 3;

let websocket = null;
let uuid = null;
let actionInfo = null;
let kind = 'legacy';
let settings = {};
let profileCount = DEFAULT_PROFILES;
let stages = [];

const $ = (id) => document.getElementById(id);

// Called by Stream Deck when the inspector loads
function connectElgatoStreamDeckSocket(port, pluginUUID, registerEvent, info, action) {
    uuid = pluginUUID;
    actionInfo = JSON.parse(action);
    kind = ACTIONS[actionInfo.action] || 'legacy';
    settings = actionInfo.payload.settings || {};

    websocket = new WebSocket(`ws://127.0.0.1:${port}`);

    websocket.onopen = () => {
        websocket.send(JSON.stringify({ event: registerEvent, uuid: uuid }));
        websocket.send(JSON.stringify({ event: 'getGlobalSettings', context: uuid }));
        $('heading').textContent = HEADINGS[kind];
        buildProfileControls();
        buildStageOptions();
        updateUI();
        sendToPlugin({ command: 'getState' });
    };

    websocket.onmessage = (evt) => {
        const data = JSON.parse(evt.data);
        switch (data.event) {
            case 'didReceiveSettings':
                settings = data.payload.settings || {};
                updateUI();
                break;
            case 'didReceiveGlobalSettings':
                $('installPath').value = (data.payload.settings || {}).installPath || '';
                break;
            case 'sendToPropertyInspector':
                if (data.payload.event === 'deviceState') {
                    updateStatus(data.payload);
                }
                break;
        }
    };
}

// Profile dropdown and cycle checkboxes for `profileCount` profiles
function buildProfileControls() {
    const select = $('profile');
    select.replaceChildren();
    const group = $('profileCheckboxes');
    group.replaceChildren();
    for (let i = 1; i <= profileCount; i++) {
        const opt = document.createElement('option');
        opt.value = String(i);
        opt.textContent = `P${i}`;
        select.appendChild(opt);

        const item = document.createElement('div');
        item.className = 'checkbox-item';
        const box = document.createElement('input');
        box.type = 'checkbox';
        box.id = `profile${i}`;
        box.value = String(i);
        box.addEventListener('change', saveSettings);
        const label = document.createElement('label');
        label.htmlFor = box.id;
        label.textContent = `P${i}`;
        item.append(box, label);
        group.appendChild(item);
    }
}

// Stage dropdown: the active profile's stages with their DPI
function buildStageOptions() {
    const select = $('stage');
    select.replaceChildren();
    const count = Math.max(stages.length, 1);
    for (let i = 1; i <= Math.max(count, settings.stage || 1); i++) {
        const opt = document.createElement('option');
        opt.value = String(i);
        opt.textContent = stages[i - 1] ? `Stage ${i} (${stages[i - 1]} DPI)` : `Stage ${i}`;
        select.appendChild(opt);
    }
}

function updateStatus(state) {
    if (state.profiles && state.profiles !== profileCount) {
        profileCount = state.profiles;
        buildProfileControls();
        updateUI();
    }
    if (state.stages && JSON.stringify(state.stages) !== JSON.stringify(stages)) {
        stages = state.stages;
        buildStageOptions();
        updateUI();
    }

    const line = (text, className) => {
        const el = document.createElement('div');
        el.textContent = text;
        if (className) el.className = className;
        return el;
    };
    const statusEl = $('status');
    const name = state.deviceName || 'Lamzu mouse';
    if (state.agent === 'not_running') {
        statusEl.replaceChildren(
            line('lamzuctl agent not running', 'status-disconnected'),
            line('Press the key to start it')
        );
    } else if (state.agent === 'mismatch') {
        statusEl.replaceChildren(line('Update lamzuctl', 'status-disconnected'));
    } else if (state.agent === 'connecting') {
        statusEl.replaceChildren(line('Connecting...'));
    } else if (state.status === 'connected') {
        statusEl.replaceChildren(
            line(name, 'status-connected'),
            line(`Profile ${state.profile}, DPI stage ${state.dpiStage}`),
            line(`Battery ${state.battery}%${state.charging ? ' (charging)' : ''}`)
        );
    } else if (state.status === 'asleep') {
        statusEl.replaceChildren(
            line(name, 'status-asleep'),
            line('Mouse is asleep or out of range')
        );
    } else {
        statusEl.replaceChildren(line('No mouse connected', 'status-disconnected'));
    }
}

function show(id, visible) {
    $(id).classList.toggle('hidden', !visible);
}

function updateUI() {
    const selected = settings.selectedValues || [];
    for (let i = 1; i <= profileCount; i++) {
        $(`profile${i}`).checked = selected.includes(i);
    }
    $('showBattery').checked = !!settings.showBattery;
    $('mode').value = settings.mode || 'battery';
    $('profilePress').value = settings.press === 'set' ? 'set' : 'cycle';
    $('profile').value = String(settings.profile || 1);
    $('dpiPress').value = ['set', 'up', 'down'].includes(settings.press) ? settings.press : 'cycle';
    $('stage').value = String(settings.stage || 1);

    const legacyMode = $('mode').value;
    const profilePress = $('profilePress').value;
    const dpiPress = $('dpiPress').value;
    show('mode-container', kind === 'legacy');
    show('profile-press-container', kind === 'profile');
    show('profile-container', kind === 'profile' && profilePress === 'set');
    show('profiles-container',
        (kind === 'profile' && profilePress === 'cycle') ||
        (kind === 'legacy' && legacyMode === 'profile'));
    show('dpi-press-container', kind === 'dpi');
    show('stage-container', kind === 'dpi' && dpiPress === 'set');
    show('battery-toggle-container',
        kind === 'profile' || kind === 'dpi' || (kind === 'legacy' && legacyMode !== 'battery'));
}

function checkedProfiles() {
    const values = [];
    for (let i = 1; i <= profileCount; i++) {
        if ($(`profile${i}`).checked) values.push(i);
    }
    return values;
}

function sendToPlugin(payload) {
    if (websocket && websocket.readyState === WebSocket.OPEN) {
        websocket.send(JSON.stringify({
            event: 'sendToPlugin',
            action: actionInfo.action,
            context: uuid,
            payload: payload,
        }));
    }
}

function saveSettings() {
    const showBattery = $('showBattery').checked;
    if (kind === 'profile') {
        settings = {
            press: $('profilePress').value,
            profile: parseInt($('profile').value, 10) || 1,
            selectedValues: checkedProfiles(),
            showBattery: showBattery,
        };
    } else if (kind === 'dpi') {
        settings = {
            press: $('dpiPress').value,
            stage: parseInt($('stage').value, 10) || 1,
            showBattery: showBattery,
        };
    } else if (kind === 'legacy') {
        const mode = $('mode').value;
        settings = {
            mode: mode,
            selectedValues: mode === 'profile' ? checkedProfiles() : [],
            showBattery: showBattery,
        };
    } else {
        settings = {};
    }
    updateUI();
    if (websocket && websocket.readyState === WebSocket.OPEN) {
        websocket.send(JSON.stringify({ event: 'setSettings', context: uuid, payload: settings }));
    }
}

function saveGlobalSettings() {
    if (websocket && websocket.readyState === WebSocket.OPEN) {
        websocket.send(JSON.stringify({
            event: 'setGlobalSettings',
            context: uuid,
            payload: { installPath: $('installPath').value.trim() },
        }));
    }
}

document.addEventListener('DOMContentLoaded', () => {
    for (const id of ['mode', 'profilePress', 'profile', 'dpiPress', 'stage', 'showBattery']) {
        $(id).addEventListener('change', saveSettings);
    }
    $('installPath').addEventListener('change', saveGlobalSettings);
    $('refreshBtn').addEventListener('click', () => {
        sendToPlugin({ command: 'reconnect' });
        sendToPlugin({ command: 'getState' });
    });
});
