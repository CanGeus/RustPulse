'use strict';

/*
 * RustPulse frontend logic (Phase 5).
 *
 * One script drives three pages, selected by `data-page` on <body>:
 *   dashboard - admin UI, talks to the authenticated /api routes and /api/events
 *   login     - first-run setup and sign-in
 *   status    - read-only public page, uses /api/public/status and /api/public/events
 *
 * Rendering is plain template strings with values escaped through `esc()`.
 * No CDN, framework or runtime is required: the compiled CSS and this file are
 * embedded into the Rust binary by rust-embed.
 */

const page = document.body.dataset.page || '';
const $ = (selector, root = document) => root.querySelector(selector);
const $$ = (selector, root = document) => Array.from(root.querySelectorAll(selector));

const REDACTED = '<redacted>';

const state = {
    monitors: [],
    history: new Map(),
    channels: [],
    channelInitial: { chat_id: '', url: '' },
    editingMonitorId: null,
    editingChannelId: null,
    detailedMonitorId: null,
    search: '',
    generatedAt: null,
    stream: null,
};

const icon = {
    pulse: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 12h4l2.5-6 3.5 12 2.5-6H22"></path></svg>',
    eye: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" aria-hidden="true"><path d="M2.5 12S6 6 12 6s9.5 6 9.5 6-3.5 6-9.5 6-9.5-6-9.5-6Z"></path><circle cx="12" cy="12" r="2.8"></circle></svg>',
    pencil: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 20h4L18.5 9.5a2.12 2.12 0 0 0-3-3L5 17v3Z"></path><path d="m13.5 6.5 3 3"></path></svg>',
    pause: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M9 5v14M15 5v14"></path></svg>',
    play: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" aria-hidden="true"><path d="m8 5 11 7-11 7V5Z"></path></svg>',
    trash: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13"></path></svg>',
};

// ---------------------------------------------------------------------------
// HTTP and formatting helpers
// ---------------------------------------------------------------------------

async function api(path, { method = 'GET', body } = {}) {
    const options = {
        method,
        credentials: 'same-origin',
        headers: { Accept: 'application/json' },
    };
    if (body !== undefined) {
        options.headers['Content-Type'] = 'application/json';
        options.body = JSON.stringify(body);
    }

    const response = await fetch(path, options);

    if (response.status === 401) {
        if (page !== 'login') {
            window.location.assign('/login');
        }
        throw new Error('Authentication required');
    }

    if (!response.ok) {
        throw new Error(await errorMessage(response));
    }

    if (response.status === 204) return null;
    return response.json();
}

async function errorMessage(response) {
    try {
        const data = await response.json();
        if (data && typeof data.error === 'string') return data.error;
    } catch (_) {
        // Body is not JSON; fall back to the status line.
    }
    return `${response.status} ${response.statusText}`;
}

function esc(value) {
    return String(value ?? '')
        .replaceAll('&', '&amp;')
        .replaceAll('<', '&lt;')
        .replaceAll('>', '&gt;')
        .replaceAll('"', '&quot;')
        .replaceAll("'", '&#39;');
}

function setText(id, value) {
    const element = document.getElementById(id);
    if (element) element.textContent = value;
}

function parseTimestamp(value) {
    if (!value) return null;
    const hasZone = /(?:Z|[+-]\d{2}:?\d{2})$/i.test(value);
    const date = new Date(hasZone ? value : `${value}Z`);
    return Number.isNaN(date.getTime()) ? null : date;
}

function formatDateTime(value) {
    const date = parseTimestamp(value);
    if (!date) return '—';
    return date.toLocaleString(undefined, {
        year: 'numeric',
        month: 'short',
        day: '2-digit',
        hour: '2-digit',
        minute: '2-digit',
        second: '2-digit',
    });
}

function timeAgo(value) {
    const date = parseTimestamp(value);
    if (!date) return 'never';
    const seconds = Math.round((Date.now() - date.getTime()) / 1000);
    if (seconds < 5) return 'just now';
    if (seconds < 60) return `${seconds}s ago`;
    const minutes = Math.round(seconds / 60);
    if (minutes < 60) return `${minutes}m ago`;
    const hours = Math.round(minutes / 60);
    if (hours < 24) return `${hours}h ago`;
    const days = Math.round(hours / 24);
    return `${days}d ago`;
}

function formatLatency(value) {
    return value == null ? '—' : `${Math.round(value)} ms`;
}

function statusMeta(monitor) {
    if (!monitor.is_active) return { label: 'Paused', cls: 'status-paused' };
    switch (monitor.status) {
        case 'UP':
            return { label: 'Up', cls: 'status-up' };
        case 'DOWN':
            return { label: 'Down', cls: 'status-down' };
        case 'PENDING':
            return { label: 'Retrying', cls: 'status-pending' };
        default:
            return { label: 'Unknown', cls: 'status-unknown' };
    }
}

function statusPill(monitor) {
    const meta = statusMeta(monitor);
    return `<span class="status-pill ${meta.cls}">${meta.label}</span>`;
}

function monitorTarget(monitor) {
    if (monitor.monitor_type === 'tcp') return `${monitor.target}:${monitor.port ?? '?'}`;
    return monitor.target;
}

function historyClass(beat, monitor) {
    if (!beat) return 'history-empty';
    if (beat.status === 'UP') {
        const threshold = monitor?.latency_threshold_ms;
        if (threshold && beat.latency_ms != null && beat.latency_ms > threshold) return 'history-warn';
        return 'history-up';
    }
    if (beat.status === 'DOWN') return 'history-down';
    if (beat.status === 'PENDING') return 'history-pending';
    return 'history-empty';
}

function historyBar(beats, monitor) {
    const cells = [];
    const slice = Array.isArray(beats) ? beats.slice(-30) : [];
    for (let index = slice.length; index < 30; index += 1) {
        cells.push('<span class="history-cell history-empty"></span>');
    }
    for (const beat of slice) {
        const title = `${beat.status} · ${formatLatency(beat.latency_ms)} · ${formatDateTime(beat.checked_at)}`;
        cells.push(
            `<span class="history-cell ${historyClass(beat, monitor)}" title="${esc(title)}"></span>`,
        );
    }
    const label = `Last ${slice.length} checks`;
    return `<div class="history-bar" role="img" aria-label="${esc(label)}">${cells.join('')}</div>`;
}

function showToast(message, kind = 'info') {
    const container = $('#toast-container');
    if (!container) return;
    const toast = document.createElement('div');
    toast.className = `toast toast-${kind}`;
    toast.textContent = message;
    container.appendChild(toast);
    window.setTimeout(() => {
        toast.classList.add('toast-out');
        window.setTimeout(() => toast.remove(), 250);
    }, 4200);
}

function setLive(stateId, labelId, live, label) {
    const holder = document.getElementById(stateId);
    const text = document.getElementById(labelId);
    if (holder) {
        holder.classList.toggle('is-live', live);
        holder.classList.toggle('is-offline', !live);
    }
    if (text) text.textContent = label;
}

function openDialog(dialog) {
    if (!dialog) return;
    if (typeof dialog.showModal === 'function') {
        if (!dialog.open) dialog.showModal();
    } else {
        dialog.setAttribute('open', '');
    }
}

function closeDialog(dialog) {
    if (!dialog) return;
    if (typeof dialog.close === 'function') dialog.close();
    else dialog.removeAttribute('open');
}

function bindDialogClosers() {
    $$('dialog').forEach((dialog) => {
        dialog.addEventListener('click', (event) => {
            if (event.target === dialog) closeDialog(dialog);
        });
    });
    $$('[data-close]').forEach((button) => {
        button.addEventListener('click', () => closeDialog(button.closest('dialog')));
    });
}

function confirmAction({ title = 'Confirm action', subtitle = 'This action cannot be undone.', message, confirmLabel = 'Delete' }) {
    const dialog = $('#confirm-dialog');
    if (!dialog) {
        return Promise.resolve(window.confirm(message));
    }

    setText('confirm-title', title);
    setText('confirm-subtitle', subtitle);
    setText('confirm-message', message);
    setText('confirm-accept', confirmLabel);

    return new Promise((resolve) => {
        let settled = false;
        const acceptBtn = $('#confirm-accept');
        const cancelBtns = $$('[data-confirm-cancel]', dialog);

        const finish = (confirmed) => {
            if (settled) return;
            settled = true;
            acceptBtn?.removeEventListener('click', onAccept);
            cancelBtns.forEach((btn) => btn.removeEventListener('click', onCancel));
            dialog.removeEventListener('close', onClose);
            closeDialog(dialog);
            resolve(confirmed);
        };

        const onAccept = () => finish(true);
        const onCancel = () => finish(false);
        const onClose = () => finish(false);

        acceptBtn?.addEventListener('click', onAccept);
        cancelBtns.forEach((btn) => btn.addEventListener('click', onCancel));
        dialog.addEventListener('close', onClose);

        openDialog(dialog);
        window.setTimeout(() => $('#confirm-cancel')?.focus(), 30);
    });
}

// ---------------------------------------------------------------------------
// Dashboard
// ---------------------------------------------------------------------------

async function initDashboard() {
    bindDialogClosers();

    $('#logout-btn')?.addEventListener('click', logout);
    $('#add-monitor-btn')?.addEventListener('click', () => openMonitorDialog(null));
    $('#monitor-groups')?.addEventListener('click', onMonitorAction);
    $('#monitor-form')?.addEventListener('submit', submitMonitor);
    $('#monitor-type')?.addEventListener('change', updateTypeFields);
    $('#search-input')?.addEventListener('input', (event) => {
        state.search = event.target.value.trim().toLowerCase();
        renderMonitors();
    });

    $('#export-btn')?.addEventListener('click', exportMonitors);
    $('#import-btn')?.addEventListener('click', () => $('#import-file')?.click());
    $('#import-file')?.addEventListener('change', importMonitors);

    $('#channels-btn')?.addEventListener('click', openChannels);
    $('#add-channel-btn')?.addEventListener('click', () => openChannelDialog(null));
    $('#channel-form')?.addEventListener('submit', submitChannel);
    $('#channel-type')?.addEventListener('change', updateChannelFields);
    $('#channels-list')?.addEventListener('click', onChannelAction);
    $('#channels-list')?.addEventListener('change', onChannelToggle);

    try {
        await loadDashboard();
    } catch (error) {
        showToast(error.message, 'error');
    }

    loadAdmin();
    connectStream();

    window.setInterval(() => renderMonitors(), 30000);
}

async function loadAdmin() {
    try {
        const me = await api('/api/auth/me');
        setText('admin-name', me.username || '');
    } catch (_) {
        // The redirect in `api()` handles an expired session.
    }
}

async function loadDashboard() {
    const monitors = await api('/api/monitors');
    state.monitors = Array.isArray(monitors) ? monitors : [];
    state.history = new Map();
    await loadHistories(state.monitors.map((monitor) => monitor.id));
    renderAll();
}

async function loadHistories(ids) {
    await Promise.all(
        ids.map(async (id) => {
            try {
                const beats = await api(`/api/monitors/${id}/heartbeats?limit=30`);
                state.history.set(id, Array.isArray(beats) ? beats.slice().reverse() : []);
            } catch (_) {
                state.history.set(id, []);
            }
        }),
    );
}

function renderAll() {
    renderStats();
    renderMonitors();
}

function computeStats() {
    let up = 0;
    let down = 0;
    let pending = 0;
    let paused = 0;
    const latencies = [];

    for (const monitor of state.monitors) {
        if (!monitor.is_active) {
            paused += 1;
            continue;
        }
        if (monitor.status === 'UP') {
            up += 1;
            if (typeof monitor.latency_ms === 'number') latencies.push(monitor.latency_ms);
        } else if (monitor.status === 'DOWN') {
            down += 1;
        } else if (monitor.status === 'PENDING') {
            pending += 1;
        }
    }

    const average = latencies.length
        ? latencies.reduce((sum, value) => sum + value, 0) / latencies.length
        : null;

    return { total: state.monitors.length, up, down, pending, paused, average };
}

function renderStats() {
    const stats = computeStats();
    setText('stat-total', stats.total);
    setText('stat-paused', `${stats.paused} paused`);
    setText('stat-up', stats.up);
    setText('stat-down', stats.down);
    setText('stat-pending', stats.pending);
    setText('stat-latency', stats.average == null ? '—' : Math.round(stats.average));
}

function renderMonitors() {
    const container = $('#monitor-groups');
    if (!container) return;

    if (!state.monitors.length) {
        container.innerHTML = emptyMonitors();
        return;
    }

    const query = state.search;
    const monitors = state.monitors.filter((monitor) => {
        if (!query) return true;
        return [monitor.name, monitor.group_name, monitor.target, monitor.monitor_type]
            .join(' ')
            .toLowerCase()
            .includes(query);
    });

    if (!monitors.length) {
        container.innerHTML = `<div class="px-6 py-12 text-center text-sm text-slate-500">No monitor matches “${esc(state.search)}”.</div>`;
        return;
    }

    const groups = new Map();
    for (const monitor of monitors) {
        const key = monitor.group_name || 'General';
        if (!groups.has(key)) groups.set(key, []);
        groups.get(key).push(monitor);
    }

    container.innerHTML = Array.from(groups.entries())
        .map(
            ([group, rows]) => `
            <section>
                <div class="flex items-center justify-between gap-3 bg-slate-50 px-4 py-2">
                    <h2 class="text-xs font-bold uppercase tracking-wider text-navy-800">${esc(group)}</h2>
                    <span class="text-[11px] font-medium text-slate-400">${rows.length} monitor${rows.length === 1 ? '' : 's'}</span>
                </div>
                <div class="divide-y divide-slate-100">${rows.map(monitorRow).join('')}</div>
            </section>`,
        )
        .join('');
}

function emptyMonitors() {
    return `<div class="px-6 py-14 text-center">
        <div class="mx-auto flex h-12 w-12 items-center justify-center rounded-2xl bg-navy-950 text-accent">${icon.pulse}</div>
        <h2 class="mt-4 text-base font-bold text-navy-950">No monitors yet</h2>
        <p class="mx-auto mt-1 max-w-sm text-sm text-slate-500">Add your first HTTP, TCP or ping check to start collecting uptime data.</p>
        <button type="button" class="btn btn-primary mt-5" data-action="add">Add monitor</button>
    </div>`;
}

function isHighLatency(monitor) {
    return (
        monitor.is_active &&
        monitor.status === 'UP' &&
        Boolean(monitor.latency_threshold_ms) &&
        monitor.latency_ms != null &&
        monitor.latency_ms > monitor.latency_threshold_ms
    );
}

function monitorRow(monitor) {
    const history = state.history.get(monitor.id) || [];
    const lastCheck = monitor.checked_at ? timeAgo(monitor.checked_at) : 'never checked';
    const slow = isHighLatency(monitor);
    const toggle = monitor.is_active
        ? `<button type="button" class="icon-btn" data-action="pause" data-id="${monitor.id}" title="Pause monitoring" aria-label="Pause monitoring">${icon.pause}</button>`
        : `<button type="button" class="icon-btn" data-action="resume" data-id="${monitor.id}" title="Resume monitoring" aria-label="Resume monitoring">${icon.play}</button>`;

    return `<div class="flex flex-col gap-3 px-4 py-3.5 transition-colors hover:bg-slate-50/70 md:flex-row md:items-center md:gap-4">
        <div class="min-w-0 flex-1">
            <div class="flex flex-wrap items-center gap-2">
                <p class="truncate text-sm font-semibold text-navy-950">${esc(monitor.name)}</p>
                <span class="rounded border border-slate-200 bg-slate-50 px-1.5 py-0.5 text-[10px] font-bold uppercase tracking-wider text-slate-500">${esc(monitor.monitor_type)}</span>
                ${slow ? '<span class="rounded border border-warn/30 bg-warn/10 px-1.5 py-0.5 text-[10px] font-bold uppercase tracking-wider text-warn">Slow</span>' : ''}
            </div>
            <p class="mt-0.5 truncate text-xs text-slate-500" title="${esc(monitorTarget(monitor))}">${esc(monitorTarget(monitor))}</p>
        </div>
        <div class="flex items-center md:w-60 md:shrink-0 md:justify-center">${historyBar(history, monitor)}</div>
        <div class="flex items-center justify-between gap-3 md:w-48 md:shrink-0 md:justify-end">
            ${statusPill(monitor)}
            <div class="text-right">
                <p class="text-xs font-semibold ${slow ? 'text-warn' : 'text-slate-700'}">${formatLatency(monitor.latency_ms)}</p>
                <p class="text-[11px] text-slate-400">${esc(lastCheck)}</p>
            </div>
        </div>
        <div class="flex items-center justify-end gap-1 md:ml-1 md:shrink-0">
            <button type="button" class="icon-btn" data-action="details" data-id="${monitor.id}" title="View details" aria-label="View details">${icon.eye}</button>
            <button type="button" class="icon-btn" data-action="edit" data-id="${monitor.id}" title="Edit monitor" aria-label="Edit monitor">${icon.pencil}</button>
            ${toggle}
            <button type="button" class="icon-btn is-danger" data-action="delete" data-id="${monitor.id}" title="Delete monitor" aria-label="Delete monitor">${icon.trash}</button>
        </div>
    </div>`;
}

async function onMonitorAction(event) {
    const button = event.target.closest('button[data-action]');
    if (!button) return;

    const action = button.dataset.action;
    if (action === 'add') {
        openMonitorDialog(null);
        return;
    }

    const id = Number(button.dataset.id);
    const monitor = state.monitors.find((entry) => entry.id === id);
    if (!monitor) return;

    if (action === 'details') {
        openDetails(id);
    } else if (action === 'edit') {
        openMonitorDialog(monitor);
    } else if (action === 'pause' || action === 'resume') {
        await toggleMonitor(monitor, action);
    } else if (action === 'delete') {
        await deleteMonitor(monitor);
    }
}

async function toggleMonitor(monitor, action) {
    try {
        await api(`/api/monitors/${monitor.id}/${action}`, { method: 'POST' });
        showToast(`${monitor.name} ${action === 'pause' ? 'paused' : 'resumed'}`, 'success');
        await loadDashboard();
    } catch (error) {
        showToast(error.message, 'error');
    }
}

async function deleteMonitor(monitor) {
    const confirmed = await confirmAction({
        title: 'Delete monitor',
        subtitle: 'All recorded heartbeat history for this monitor will be removed.',
        message: `Delete "${monitor.name}" and its heartbeat history?`,
        confirmLabel: 'Delete monitor',
    });
    if (!confirmed) return;
    try {
        await api(`/api/monitors/${monitor.id}`, { method: 'DELETE' });
        state.history.delete(monitor.id);
        showToast(`${monitor.name} deleted`, 'success');
        await loadDashboard();
    } catch (error) {
        showToast(error.message, 'error');
    }
}

function openMonitorDialog(monitor) {
    const form = $('#monitor-form');
    if (!form) return;

    state.editingMonitorId = monitor ? monitor.id : null;
    form.reset();
    setText('monitor-dialog-title', monitor ? 'Edit monitor' : 'Add monitor');
    setText('monitor-submit', monitor ? 'Save changes' : 'Create monitor');

    const values = monitor || {
        name: '',
        group_name: '',
        monitor_type: 'http',
        target: '',
        port: null,
        interval_sec: 60,
        timeout_ms: 5000,
        max_retries: 3,
        latency_threshold_ms: 500,
        is_active: true,
    };

    $('#monitor-name').value = values.name || '';
    $('#monitor-group').value = values.group_name || '';
    $('#monitor-type').value = values.monitor_type || 'http';
    $('#monitor-target').value = values.target || '';
    $('#monitor-port').value = values.port ?? '';
    $('#monitor-interval').value = values.interval_sec ?? 60;
    $('#monitor-timeout').value = values.timeout_ms ?? 5000;
    $('#monitor-retries').value = values.max_retries ?? 3;
    $('#monitor-threshold').value = values.latency_threshold_ms ?? '';
    $('#monitor-active').checked = values.is_active !== false;

    updateTypeFields();
    openDialog($('#monitor-dialog'));
    window.setTimeout(() => $('#monitor-name')?.focus(), 30);
}

function updateTypeFields() {
    const type = $('#monitor-type')?.value || 'http';
    const portWrap = $('#monitor-port-wrap');
    if (portWrap) portWrap.classList.toggle('hidden', type !== 'tcp');

    const hint = $('#monitor-target-hint');
    if (hint) {
        hint.textContent =
            type === 'http'
                ? 'Full URL, e.g. https://example.com/health'
                : type === 'tcp'
                  ? 'Hostname or IP address without a scheme'
                  : 'Hostname or IP address to ping';
    }

    const target = $('#monitor-target');
    if (target) {
        target.placeholder = type === 'http' ? 'https://example.com/health' : 'example.com';
    }
}

async function submitMonitor(event) {
    event.preventDefault();

    const type = $('#monitor-type').value;
    const port = $('#monitor-port').value.trim();
    if (type === 'tcp' && !port) {
        showToast('TCP monitors require a port', 'error');
        return;
    }

    const threshold = $('#monitor-threshold').value.trim();
    const payload = {
        name: $('#monitor-name').value.trim(),
        group_name: $('#monitor-group').value.trim(),
        monitor_type: type,
        target: $('#monitor-target').value.trim(),
        port: type === 'tcp' ? Number(port) : null,
        interval_sec: Number($('#monitor-interval').value),
        timeout_ms: Number($('#monitor-timeout').value),
        max_retries: Number($('#monitor-retries').value),
        latency_threshold_ms: threshold === '' ? null : Number(threshold),
        is_active: $('#monitor-active').checked,
    };

    const submit = $('#monitor-submit');
    if (submit) submit.disabled = true;

    try {
        if (state.editingMonitorId) {
            await api(`/api/monitors/${state.editingMonitorId}`, { method: 'PATCH', body: payload });
            showToast('Monitor updated', 'success');
        } else {
            await api('/api/monitors', { method: 'POST', body: payload });
            showToast('Monitor created', 'success');
        }
        state.editingMonitorId = null;
        closeDialog($('#monitor-dialog'));
        await loadDashboard();
    } catch (error) {
        showToast(error.message, 'error');
    } finally {
        if (submit) submit.disabled = false;
    }
}

async function openDetails(id) {
    const monitor = state.monitors.find((entry) => entry.id === id);
    if (!monitor) return;

    state.detailedMonitorId = id;
    setText('detail-title', monitor.name);
    const body = $('#detail-body');
    if (body) body.innerHTML = '<p class="text-sm text-slate-500">Loading history…</p>';
    openDialog($('#detail-dialog'));

    try {
        const [uptime, beats] = await Promise.all([
            api(`/api/monitors/${id}/uptime`),
            api(`/api/monitors/${id}/heartbeats?limit=30`),
        ]);
        if (state.detailedMonitorId !== id || !body) return;
        const ordered = Array.isArray(beats) ? beats.slice().reverse() : [];
        body.innerHTML = detailMarkup(monitor, uptime, ordered);
    } catch (error) {
        if (body) body.innerHTML = `<p class="text-sm text-down">${esc(error.message)}</p>`;
    }
}

function detailMarkup(monitor, uptime, ascendingBeats) {
    const uptimeCards = [
        ['Last 24 hours', uptime?.uptime_24h],
        ['Last 7 days', uptime?.uptime_7d],
        ['Last 30 days', uptime?.uptime_30d],
    ]
        .map(([label, value]) => {
            const percent = typeof value === 'number' ? value : null;
            const cls =
                percent == null
                    ? 'text-slate-400'
                    : percent >= 99
                      ? 'text-up'
                      : percent >= 95
                        ? 'text-warn'
                        : 'text-down';
            return `<div class="rounded-xl border border-slate-200 bg-slate-50 px-3 py-3 text-center">
                <p class="text-[11px] font-semibold uppercase tracking-wider text-slate-500">${label}</p>
                <p class="mt-1 text-xl font-bold ${cls}">${percent == null ? '—' : `${percent.toFixed(2)}%`}</p>
            </div>`;
        })
        .join('');

    const rows = ascendingBeats.length
        ? ascendingBeats
              .slice()
              .reverse()
              .map((beat) => {
                  const cls =
                      beat.status === 'UP'
                          ? 'status-up'
                          : beat.status === 'DOWN'
                            ? 'status-down'
                            : 'status-pending';
                  return `<tr class="border-b border-slate-100 last:border-0">
                      <td class="whitespace-nowrap px-3 py-2"><span class="status-pill ${cls}">${esc(beat.status)}</span></td>
                      <td class="whitespace-nowrap px-3 py-2 text-slate-600">${formatLatency(beat.latency_ms)}</td>
                      <td class="whitespace-nowrap px-3 py-2 text-slate-500">${esc(formatDateTime(beat.checked_at))}</td>
                      <td class="min-w-[12rem] break-words px-3 py-2 text-xs text-slate-500">${esc(beat.error_message || '—')}</td>
                  </tr>`;
              })
              .join('')
        : '<tr><td colspan="4" class="px-3 py-6 text-center text-sm text-slate-400">No checks recorded yet.</td></tr>';

    return `<div class="flex flex-wrap items-center gap-2">
            ${statusPill(monitor)}
            <span class="text-sm text-slate-600">${esc(monitorTarget(monitor))}</span>
            <span class="text-xs text-slate-400">every ${monitor.interval_sec}s · timeout ${monitor.timeout_ms} ms · ${monitor.max_retries} retries</span>
            <span class="ml-auto text-xs text-slate-400">last check ${esc(monitor.checked_at ? timeAgo(monitor.checked_at) : 'never')}</span>
        </div>
        <div class="mt-4 grid gap-2 sm:grid-cols-3">${uptimeCards}</div>
        <div class="mt-5 overflow-x-auto rounded-xl border border-slate-200">
            <table class="w-full text-left text-sm">
                <thead class="bg-slate-50 text-[11px] uppercase tracking-wider text-slate-500">
                    <tr>
                        <th class="px-3 py-2 font-semibold">Status</th>
                        <th class="px-3 py-2 font-semibold">Latency</th>
                        <th class="px-3 py-2 font-semibold">Checked</th>
                        <th class="px-3 py-2 font-semibold">Detail</th>
                    </tr>
                </thead>
                <tbody>${rows}</tbody>
            </table>
        </div>
        <p class="mt-3 text-xs text-slate-400">Uptime ignores <code class="rounded bg-slate-100 px-1">PENDING</code> retries.</p>`;
}

// ---------------------------------------------------------------------------
// Notification channels
// ---------------------------------------------------------------------------

async function openChannels() {
    openDialog($('#channels-dialog'));
    await loadChannels();
}

async function loadChannels() {
    const list = $('#channels-list');
    if (!list) return;
    list.innerHTML = '<p class="px-5 py-6 text-sm text-slate-500">Loading channels…</p>';

    try {
        const channels = await api('/api/notification-channels');
        state.channels = Array.isArray(channels) ? channels : [];
        renderChannels();
    } catch (error) {
        list.innerHTML = `<p class="px-5 py-6 text-sm text-down">${esc(error.message)}</p>`;
    }
}

function channelSummary(channel) {
    if (channel.channel_type === 'telegram') {
        const chat = channel.config?.chat_id || '—';
        return `chat ${esc(chat)} · token ${esc(REDACTED)}`;
    }
    return `${esc(REDACTED)}`;
}

function renderChannels() {
    const list = $('#channels-list');
    if (!list) return;

    if (!state.channels.length) {
        list.innerHTML = `<div class="px-5 py-10 text-center">
            <p class="text-sm font-semibold text-navy-950">No channels configured</p>
            <p class="mt-1 text-xs text-slate-500">Add Telegram or a webhook to receive UP/DOWN transitions.</p>
        </div>`;
        return;
    }

    list.innerHTML = state.channels
        .map(
            (channel) => `<div class="flex flex-col gap-3 px-5 py-4 sm:flex-row sm:items-center">
                <div class="min-w-0 flex-1">
                    <div class="flex flex-wrap items-center gap-2">
                        <p class="truncate text-sm font-semibold text-navy-950">${esc(channel.name)}</p>
                        <span class="rounded border border-slate-200 bg-slate-50 px-1.5 py-0.5 text-[10px] font-bold uppercase tracking-wider text-slate-500">${esc(channel.channel_type)}</span>
                    </div>
                    <p class="mt-0.5 truncate text-xs text-slate-500">${channelSummary(channel)}</p>
                </div>
                <label class="inline-flex items-center gap-2 text-xs font-medium text-slate-600">
                    <input type="checkbox" class="h-4 w-4 rounded border-slate-300 accent-navy-800" data-channel-toggle="${channel.id}" ${channel.is_active ? 'checked' : ''}>
                    ${channel.is_active ? 'Active' : 'Paused'}
                </label>
                <div class="flex items-center gap-1">
                    <button type="button" class="icon-btn" data-channel-action="edit" data-id="${channel.id}" title="Edit channel">${icon.pencil}</button>
                    <button type="button" class="icon-btn is-danger" data-channel-action="delete" data-id="${channel.id}" title="Delete channel">${icon.trash}</button>
                </div>
            </div>`,
        )
        .join('');
}

async function onChannelToggle(event) {
    const input = event.target.closest('[data-channel-toggle]');
    if (!input) return;

    const id = Number(input.dataset.channelToggle);
    try {
        await api(`/api/notification-channels/${id}`, {
            method: 'PATCH',
            body: { is_active: input.checked },
        });
        showToast(`Channel ${input.checked ? 'enabled' : 'paused'}`, 'success');
    } catch (error) {
        showToast(error.message, 'error');
    }
    await loadChannels();
}

async function onChannelAction(event) {
    const button = event.target.closest('button[data-channel-action]');
    if (!button) return;

    const id = Number(button.dataset.id);
    const channel = state.channels.find((entry) => entry.id === id);
    if (!channel) return;

    if (button.dataset.channelAction === 'edit') {
        openChannelDialog(channel);
        return;
    }

    const confirmed = await confirmAction({
        title: 'Delete channel',
        subtitle: 'Notifications will no longer be sent to this destination.',
        message: `Delete notification channel "${channel.name}"?`,
        confirmLabel: 'Delete channel',
    });
    if (!confirmed) return;
    try {
        await api(`/api/notification-channels/${id}`, { method: 'DELETE' });
        showToast(`${channel.name} deleted`, 'success');
        await loadChannels();
    } catch (error) {
        showToast(error.message, 'error');
    }
}

function openChannelDialog(channel) {
    const form = $('#channel-form');
    if (!form) return;

    state.editingChannelId = channel ? channel.id : null;
    state.channelInitial = {
        chat_id: channel && channel.channel_type === 'telegram' ? channel.config?.chat_id || '' : '',
        url: '',
    };

    form.reset();
    setText('channel-dialog-title', channel ? 'Edit channel' : 'Add channel');
    setText('channel-submit', channel ? 'Save changes' : 'Create channel');

    $('#channel-name').value = channel?.name || '';
    $('#channel-type').value = channel?.channel_type || 'telegram';
    $('#channel-type').disabled = Boolean(channel);
    $('#tg-token').value = '';
    $('#tg-chat').value = channel && channel.channel_type === 'telegram' ? channel.config?.chat_id || '' : '';
    $('#webhook-url').value = '';

    const hint = $('#channel-config-hint');
    if (hint) {
        hint.textContent = channel
            ? 'Credentials are hidden. Leave the secret fields unchanged to keep them; enter the full credential to replace it.'
            : 'Credentials are stored in SQLite and never returned by the API.';
    }

    updateChannelFields();
    openDialog($('#channel-dialog'));
    window.setTimeout(() => $('#channel-name')?.focus(), 30);
}

function updateChannelFields() {
    const type = $('#channel-type')?.value || 'telegram';
    $('#channel-telegram-fields')?.classList.toggle('hidden', type !== 'telegram');
    $('#channel-webhook-fields')?.classList.toggle('hidden', type !== 'webhook');
}

async function submitChannel(event) {
    event.preventDefault();

    const type = $('#channel-type').value;
    const name = $('#channel-name').value.trim();
    const token = $('#tg-token').value.trim();
    const chat = $('#tg-chat').value.trim();
    const url = $('#webhook-url').value.trim();
    const editing = Boolean(state.editingChannelId);

    let config = null;
    if (!editing) {
        if (type === 'telegram') {
            if (!token || !chat) {
                showToast('Telegram requires both a bot token and a chat ID', 'error');
                return;
            }
            config = { bot_token: token, chat_id: chat };
        } else {
            if (!url) {
                showToast('Webhook URL is required', 'error');
                return;
            }
            config = { url };
        }
    } else if (type === 'telegram') {
        const changed = Boolean(token) || chat !== state.channelInitial.chat_id;
        if (changed) {
            if (!token || !chat) {
                showToast('Enter both the bot token and chat ID to replace the stored configuration', 'error');
                return;
            }
            config = { bot_token: token, chat_id: chat };
        }
    } else if (url) {
        config = { url };
    }

    const payload = { name };
    if (config) payload.config = config;
    if (!editing) payload.channel_type = type;

    const submit = $('#channel-submit');
    if (submit) submit.disabled = true;

    try {
        if (editing) {
            await api(`/api/notification-channels/${state.editingChannelId}`, {
                method: 'PATCH',
                body: payload,
            });
            showToast('Channel updated', 'success');
        } else {
            await api('/api/notification-channels', {
                method: 'POST',
                body: { ...payload, is_active: true },
            });
            showToast('Channel created', 'success');
        }
        state.editingChannelId = null;
        closeDialog($('#channel-dialog'));
        await loadChannels();
    } catch (error) {
        showToast(error.message, 'error');
    } finally {
        if (submit) submit.disabled = false;
    }
}

// ---------------------------------------------------------------------------
// Import / export and session
// ---------------------------------------------------------------------------

async function exportMonitors() {
    try {
        const bundle = await api('/api/monitors/export');
        const blob = new Blob([JSON.stringify(bundle, null, 2)], { type: 'application/json' });
        const url = URL.createObjectURL(blob);
        const link = document.createElement('a');
        link.href = url;
        link.download = `rustpulse-monitors-${new Date().toISOString().slice(0, 10)}.json`;
        document.body.appendChild(link);
        link.click();
        link.remove();
        URL.revokeObjectURL(url);
        const count = bundle?.monitors?.length || 0;
        showToast(`Exported ${count} monitor${count === 1 ? '' : 's'}`, 'success');
    } catch (error) {
        showToast(error.message, 'error');
    }
}

async function importMonitors(event) {
    const input = event.target;
    const file = input.files?.[0];
    input.value = '';
    if (!file) return;

    try {
        const text = await file.text();
        const bundle = JSON.parse(text);
        const result = await api('/api/monitors/import', { method: 'POST', body: bundle });
        showToast(`Imported ${result.imported} monitor${result.imported === 1 ? '' : 's'}`, 'success');
        await loadDashboard();
    } catch (error) {
        showToast(error.message, 'error');
    }
}

async function logout() {
    try {
        await api('/api/auth/logout', { method: 'POST' });
    } catch (_) {
        // The cookie is cleared client-side by redirecting to /login anyway.
    }
    window.location.assign('/login');
}

// ---------------------------------------------------------------------------
// Live updates (authenticated)
// ---------------------------------------------------------------------------

function connectStream() {
    if (typeof EventSource === 'undefined') {
        setLive('live-state', 'live-label', false, 'Live updates unavailable');
        return;
    }

    const source = new EventSource('/api/events');
    state.stream = source;

    source.addEventListener('open', () => setLive('live-state', 'live-label', true, 'Live'));

    source.addEventListener('snapshot', async (event) => {
        try {
            const monitors = JSON.parse(event.data);
            if (!Array.isArray(monitors)) return;
            state.monitors = monitors;
            await loadHistories(
                monitors.filter((monitor) => !state.history.has(monitor.id)).map((monitor) => monitor.id),
            );
            renderAll();
        } catch (_) {
            // Ignore malformed frames; the next snapshot or refresh recovers.
        }
    });

    source.addEventListener('status', async (event) => {
        try {
            await applyTransition(JSON.parse(event.data));
        } catch (_) {
            // Ignore malformed frames.
        }
    });

    source.addEventListener('lagged', () => {
        showToast('Live stream lagged — refreshing data', 'info');
        loadDashboard().catch((error) => showToast(error.message, 'error'));
    });

    source.addEventListener('error', () => setLive('live-state', 'live-label', false, 'Reconnecting…'));
}

async function applyTransition(transition) {
    if (!transition || typeof transition.monitor_id !== 'number') return;

    try {
        const [monitor, beats] = await Promise.all([
            api(`/api/monitors/${transition.monitor_id}`),
            api(`/api/monitors/${transition.monitor_id}/heartbeats?limit=30`),
        ]);
        const index = state.monitors.findIndex((entry) => entry.id === monitor.id);
        if (index >= 0) state.monitors[index] = monitor;
        else state.monitors.push(monitor);
        state.history.set(monitor.id, Array.isArray(beats) ? beats.slice().reverse() : []);
        renderAll();
    } catch (_) {
        const monitor = state.monitors.find((entry) => entry.id === transition.monitor_id);
        if (monitor) {
            monitor.status = transition.current;
            monitor.checked_at = transition.occurred_at;
            renderAll();
        }
    }

    const kind = transition.current === 'DOWN' ? 'error' : 'success';
    const detail =
        transition.current === 'DOWN' && transition.error_message
            ? ` — ${transition.error_message}`
            : '';
    showToast(`${transition.monitor_name || 'Monitor'} is ${transition.current}${detail}`, kind);
}

// ---------------------------------------------------------------------------
// Login / first-run setup
// ---------------------------------------------------------------------------

async function initLogin() {
    const form = $('#auth-form');
    if (!form) return;

    let setup = false;
    try {
        const health = await fetch('/health', { credentials: 'same-origin' }).then((response) => response.json());
        setup = Boolean(health.setup_required);
    } catch (_) {
        // Health is informative only; login still works if it is unavailable.
    }

    try {
        const response = await fetch('/api/auth/me', { credentials: 'same-origin' });
        if (response.ok) {
            window.location.replace('/');
            return;
        }
    } catch (_) {
        // Not signed in.
    }

    setText('auth-title', setup ? 'Create the admin account' : 'Sign in');
    setText(
        'auth-subtitle',
        setup
            ? 'This is the first run. The account is created once and stored locally.'
            : 'Use the admin account to open the dashboard.',
    );
    setText('auth-submit', setup ? 'Create account' : 'Sign in');
    $('#auth-confirm-wrap')?.classList.toggle('hidden', !setup);

    const password = $('#auth-password');
    if (password) password.autocomplete = setup ? 'new-password' : 'current-password';

    form.addEventListener('submit', async (event) => {
        event.preventDefault();

        const username = $('#auth-username').value.trim();
        const secret = $('#auth-password').value;

        if (setup) {
            const confirmation = $('#auth-confirm').value;
            if (secret !== confirmation) {
                showAuthError('Passwords do not match.');
                return;
            }
            if (secret.length < 8) {
                showAuthError('Password must be at least 8 characters.');
                return;
            }
        }

        const submit = $('#auth-submit');
        if (submit) submit.disabled = true;
        hideAuthError();

        try {
            const response = await fetch(setup ? '/api/auth/setup' : '/api/auth/login', {
                method: 'POST',
                credentials: 'same-origin',
                headers: { 'Content-Type': 'application/json', Accept: 'application/json' },
                body: JSON.stringify({ username, password: secret }),
            });
            if (!response.ok) throw new Error(await errorMessage(response));
            window.location.replace('/');
        } catch (error) {
            showAuthError(error.message);
            if (submit) submit.disabled = false;
        }
    });

    $('#auth-username')?.focus();
}

function showAuthError(message) {
    const element = $('#auth-error');
    if (!element) return;
    element.textContent = message;
    element.classList.remove('hidden');
}

function hideAuthError() {
    const element = $('#auth-error');
    if (!element) return;
    element.textContent = '';
    element.classList.add('hidden');
}

// ---------------------------------------------------------------------------
// Public status page
// ---------------------------------------------------------------------------

async function initStatus() {
    if (!$('#status-groups')) return;

    await loadPublicStatus();
    connectPublicStream();
    window.setInterval(() => {
        loadPublicStatus().catch(() => {});
    }, 30000);
}

async function loadPublicStatus() {
    try {
        const response = await fetch('/api/public/status', { credentials: 'same-origin' });
        if (!response.ok) throw new Error(await errorMessage(response));
        const snapshot = await response.json();
        state.monitors = Array.isArray(snapshot.monitors) ? snapshot.monitors : [];
        state.generatedAt = snapshot.generated_at || null;
        renderStatusPage();
    } catch (error) {
        showPublicError(error.message);
    }
}

function renderStatusPage() {
    const monitors = state.monitors;
    const active = monitors.filter((monitor) => monitor.is_active);
    const up = active.filter((monitor) => monitor.status === 'UP').length;
    const down = active.filter((monitor) => monitor.status === 'DOWN').length;
    const pending = active.filter((monitor) => monitor.status === 'PENDING').length;

    setText('public-up', up);
    setText('public-down', down);
    setText('public-pending', pending);
    setText('public-total', monitors.length);
    setText('last-updated', state.generatedAt ? timeAgo(state.generatedAt) : 'just now');

    const dot = $('#overall-dot');
    if (monitors.length === 0) {
        if (dot) dot.className = 'h-3 w-3 shrink-0 rounded-full bg-slate-400';
        setText('overall-title', 'No monitors published');
        setText('overall-subtitle', 'An administrator has not added any checks yet.');
    } else if (down > 0) {
        if (dot) dot.className = 'h-3 w-3 shrink-0 rounded-full bg-down';
        setText('overall-title', down === 1 ? '1 service is down' : `${down} services are down`);
        setText(
            'overall-subtitle',
            pending
                ? `${pending} service${pending === 1 ? '' : 's'} retrying before a down alert.`
                : 'Investigating the affected checks.',
        );
    } else if (pending > 0) {
        if (dot) dot.className = 'h-3 w-3 shrink-0 rounded-full bg-warn';
        setText('overall-title', 'Checks in progress');
        setText(
            'overall-subtitle',
            `${pending} service${pending === 1 ? '' : 's'} retrying; no confirmed outage.`,
        );
    } else {
        if (dot) dot.className = 'h-3 w-3 shrink-0 rounded-full bg-up';
        setText('overall-title', 'All systems operational');
        setText(
            'overall-subtitle',
            `${up} active check${up === 1 ? '' : 's'} reporting normally.`,
        );
    }

    const container = $('#status-groups');
    if (!container) return;

    if (!monitors.length) {
        container.innerHTML =
            '<div class="panel px-6 py-12 text-center text-sm text-slate-500">No monitors to display.</div>';
        return;
    }

    const groups = new Map();
    for (const monitor of monitors) {
        const key = monitor.group_name || 'General';
        if (!groups.has(key)) groups.set(key, []);
        groups.get(key).push(monitor);
    }

    container.innerHTML = Array.from(groups.entries())
        .map(
            ([group, rows]) => `<section class="panel overflow-hidden">
                <div class="flex items-center justify-between border-b border-slate-200 bg-slate-50 px-4 py-2.5">
                    <h2 class="text-xs font-bold uppercase tracking-wider text-navy-800">${esc(group)}</h2>
                    <span class="text-[11px] font-medium text-slate-400">${rows.length} monitor${rows.length === 1 ? '' : 's'}</span>
                </div>
                <div class="divide-y divide-slate-100">${rows.map(publicRow).join('')}</div>
            </section>`,
        )
        .join('');
}

function publicRow(monitor) {
    const history = Array.isArray(monitor.history) ? monitor.history : [];
    const type = monitor.monitor_type || '';
    const slow = isHighLatency(monitor);
    return `<div class="flex flex-col gap-3 px-4 py-3.5 sm:flex-row sm:items-center sm:gap-4">
        <div class="min-w-0 flex-1">
            <div class="flex flex-wrap items-center gap-2">
                <p class="truncate text-sm font-semibold text-navy-950">${esc(monitor.name)}</p>
                <span class="rounded border border-slate-200 bg-slate-50 px-1.5 py-0.5 text-[10px] font-bold uppercase tracking-wider text-slate-500">${esc(type)}</span>
                ${slow ? '<span class="rounded border border-warn/30 bg-warn/10 px-1.5 py-0.5 text-[10px] font-bold uppercase tracking-wider text-warn">Slow</span>' : ''}
            </div>
            <p class="mt-0.5 text-[11px] text-slate-400">Last check ${esc(monitor.checked_at ? timeAgo(monitor.checked_at) : 'never')}</p>
        </div>
        <div class="flex items-center sm:w-60 sm:shrink-0 sm:justify-center">${historyBar(history, monitor)}</div>
        <div class="flex items-center justify-between gap-3 sm:w-48 sm:shrink-0 sm:justify-end">
            ${statusPill(monitor)}
            <p class="text-xs font-semibold ${slow ? 'text-warn' : 'text-slate-700'}">${formatLatency(monitor.latency_ms)}</p>
        </div>
    </div>`;
}

function connectPublicStream() {
    if (typeof EventSource === 'undefined') {
        setLive('public-live', 'public-live-label', false, 'Live updates unavailable');
        return;
    }

    const source = new EventSource('/api/public/events');

    source.addEventListener('open', () => setLive('public-live', 'public-live-label', true, 'Live'));

    source.addEventListener('snapshot', (event) => {
        try {
            const snapshot = JSON.parse(event.data);
            state.monitors = Array.isArray(snapshot.monitors) ? snapshot.monitors : [];
            state.generatedAt = snapshot.generated_at || null;
            renderStatusPage();
        } catch (_) {
            // Ignore malformed frames.
        }
    });

    source.addEventListener('status', (event) => {
        try {
            const transition = JSON.parse(event.data);
            const monitor = state.monitors.find((entry) => entry.id === transition.monitor_id);
            if (!monitor) {
                loadPublicStatus().catch(() => {});
                return;
            }
            monitor.status = transition.status;
            monitor.checked_at = transition.occurred_at;
            monitor.latency_ms = null;
            const history = Array.isArray(monitor.history) ? monitor.history : [];
            history.push({
                status: transition.status,
                latency_ms: null,
                checked_at: transition.occurred_at,
            });
            monitor.history = history.slice(-30);
            state.generatedAt = new Date().toISOString();
            renderStatusPage();
        } catch (_) {
            // Ignore malformed frames.
        }
    });

    source.addEventListener('lagged', () => {
        loadPublicStatus().catch(() => {});
    });

    source.addEventListener('error', () =>
        setLive('public-live', 'public-live-label', false, 'Reconnecting…'),
    );
}

function showPublicError(message) {
    setText('overall-title', 'Status unavailable');
    setText('overall-subtitle', message);
    const dot = $('#overall-dot');
    if (dot) dot.className = 'h-3 w-3 shrink-0 rounded-full bg-down';
}

// ---------------------------------------------------------------------------
// Bootstrap
// ---------------------------------------------------------------------------

if (page === 'dashboard') {
    initDashboard();
} else if (page === 'login') {
    initLogin();
} else if (page === 'status') {
    initStatus();
}
