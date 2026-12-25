const provider = 'EXPECTED_PROVIDER';
const height = EXPECTED_HEIGHT;
const q = selector => document.querySelector(selector);
const rect = el => el.getBoundingClientRect();
const check = (label, actual, expected) => {
    if (actual !== expected) throw Error(label + ' expected ' + expected + ', got ' + actual);
};
const group = q('#' + provider + '-content');
const codex = provider === 'codex';
const rows = group.querySelectorAll(codex ? '.record' : '.credit-detail');
if (group.hidden || rows.length !== 3) return false;
await new Promise(resolve => setTimeout(resolve, 400));
const card = group.querySelector('.account-card');
const history = group.querySelector('.history');
const historyRows = group.querySelector(codex ? '#records' : '#workbuddy-details');
const pagination = group.querySelector('.history-pagination');
const footer = q('#overview-footer');
const usage = q(codex ? '#usage' : '#workbuddy-usage');
check('window including shadow', innerHeight, height + 32);
check('body', document.body.offsetHeight, height);
check('tabs and top gap', rect(card).top - rect(q('#overview-header')).bottom, height - 614);
check('account card', card.offsetHeight, 205);
check('history', history.offsetHeight, 329);
check('history rows', historyRows.offsetHeight, 238);
check('history pagination', pagination.offsetHeight, 40);
const paginationButtons = pagination.querySelectorAll('button');
check('previous arrow alignment', getComputedStyle(paginationButtons[0], '::before').top, '1px');
check('next arrow alignment', getComputedStyle(paginationButtons[1], '::after').top, '1px');
check('footer', footer.offsetHeight, 34);
check('bottom gap', height - rect(footer).bottom, 0);
check('usage overflow', usage.scrollHeight - usage.clientHeight, 0);
check('usage fields', usage.querySelectorAll(codex ? '.quota-time' : '.credit-category').length, codex ? 2 : 3);
const gear = q('#open-settings');
check('gear width', gear.offsetWidth, 28);
check('gear follows refresh', rect(gear).left > rect(q('#refresh')).right, true);
check('panel width', document.body.offsetWidth, 386);
const wait = async predicate => {
    for (let i = 0; i < 80; i++) {
        if (predicate()) return;
        await new Promise(resolve => setTimeout(resolve, 25));
    }
    throw Error('Settings timeout: ' + predicate);
};
const refreshStyle = getComputedStyle(q('#refresh'));
function checkToolbarBorder() {
    const style = getComputedStyle(gear);
    check('gear border', style.border, refreshStyle.border);
    check('gear outline', style.outlineStyle, 'none');
    check('gear shadow', style.boxShadow, 'none');
}
checkToolbarBorder();
gear.dispatchEvent(new MouseEvent('click', {bubbles:true, detail:1}));
await wait(() => q('#inline-settings')?.contentDocument?.body?.dataset.ready);
const frame = q('#inline-settings');
const settings = frame.contentDocument;
check('embedded width', frame.offsetWidth, 386);
check('embedded height', frame.offsetHeight, height);
check('embedded theme', settings.documentElement.dataset.theme, 'fjord');
check('settings loaded', !!settings.querySelector('dialog[open]'), false);
check('settings navigation', settings.querySelectorAll('.settings-tabs button').length, 4);
const area = settings.querySelector('.settings-sections');
area.scrollTop = area.scrollHeight;
check('settings scroll', area.scrollTop > 0, true);
check('language reachable', rect(settings.querySelector('#language')).bottom <= rect(area).bottom, true);
settings.querySelector('#inline-back').click();
await wait(() => !q('#inline-settings'));
check('return height', document.body.offsetHeight, height);
checkToolbarBorder();
check('return card', card.offsetHeight, 205);
check('return history', history.offsetHeight, 329);
async function toggleSource() {
    gear.click();
    await wait(() => q('#inline-settings')?.contentDocument?.body?.dataset.ready);
    const page = q('#inline-settings').contentDocument;
    const other = page.querySelector(codex ? '#source-workbuddy' : '#source-codex');
    const wasEnabled = other.checked;
    other.click();
    await wait(() => document.body.classList.contains('single-provider') === wasEnabled);
    check('height while editing sources', q('#inline-settings').offsetHeight, height);
    page.querySelector('#inline-back').click();
    await wait(() => !q('#inline-settings') && document.body.offsetHeight === (wasEnabled ? 614 : 664));
    check('card after source edit', card.offsetHeight, 205);
    check('history after source edit', history.offsetHeight, 329);
}
if (!codex) {
    await toggleSource();
    return true;
}
const recordDivider = getComputedStyle(rows[1]);
check('record divider keeps rail clear', recordDivider.boxShadow, 'none');
check('record divider starts after rail', recordDivider.backgroundImage.includes('linear-gradient'), true);
rows[0].click();
const list = q('#record-messages');
const messages = list.querySelectorAll('.record-message');
check('messages', messages.length, 2);
check('navigation gap', rect(q('#record-detail-title')).top - rect(q('.detail-navigation')).bottom, 10);
check('timeline top gap', rect(q('#record-detail-body h2')).top - rect(q('#record-detail-body')).top, 12);
check('timeline heading gap', rect(list).top - rect(q('#record-detail-body h2')).bottom, 10);
check('card gap', rect(messages[1]).top - rect(messages[0]).bottom, 10);
check('rail to card', rect(messages[0]).left - rect(list).left - 1, 16);
check('rail', getComputedStyle(list).borderLeftWidth, '1px');
check('extra rail', getComputedStyle(list, '::before').content, 'none');
const facts = q('#record-facts');
const factLabels = facts.querySelectorAll('dt');
const factValues = facts.querySelectorAll('dd');
check('fact columns', factValues.length, 3);
check('fact label size', parseFloat(getComputedStyle(factLabels[0]).fontSize), 11);
check('fact value size', parseFloat(getComputedStyle(factValues[0]).fontSize), 13);
for (const value of factValues) {
    const range = document.createRange();
    range.selectNodeContents(value);
    check('fact value single line', range.getClientRects().length, 1);
}
for (const message of messages) {
    const dot = getComputedStyle(message, '::before');
    const borderLeft = parseFloat(getComputedStyle(message).borderLeftWidth);
    const center = rect(message).left + borderLeft + parseFloat(dot.left) + parseFloat(dot.width) / 2 + parseFloat(dot.borderLeftWidth);
    check('dot size model', dot.boxSizing, 'content-box');
    check('node center offset', center - rect(list).left, 0.5);
    check('card left border', borderLeft, 1);
    check('extra connector', getComputedStyle(message, '::after').content, 'none');
    const avatar = message.querySelector('img');
    await avatar.decode();
    check('avatar', avatar.naturalWidth, 400);
    const actions = message.querySelector('.message-actions');
    check('message action gap', rect(actions).top - rect(message.querySelector('.message-text')).bottom, 4);
    const toggle = actions.querySelector('button');
    check('action top', rect(toggle).top - rect(actions).top - 1, 6);
    check('action bottom', rect(message).bottom - 1 - rect(toggle).bottom, 8);
    toggle.click();
    check('English expanded', message.querySelector('.english-text').hidden, false);
    toggle.click();
}
q('#record-back').click();
check('back', q('#record-detail').hidden, true);
for (const source of ['keyboard','hotkey']) {
    const trigger = q('#records .record');
    const record = trigger.dataset.recordId;
    trigger.click();
    check(source+' detail open', q('#record-detail').hidden, false);
    if (source==='keyboard') document.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',cancelable:true}));
    else window.__METER_NEST__.emit('panel-escape');
    check(source+' detail back', q('#record-detail').hidden, true);
    check(source+' restored record', document.activeElement.dataset.recordId, record);
    const restored = document.activeElement;
    check(source+' restored shadow', getComputedStyle(restored).boxShadow, 'none');
    check(source+' restored outline', getComputedStyle(restored).outlineStyle, 'none');
    restored.blur();
    check(source+' release focus suppression', q('#records').classList.contains('restored-focus'), false);
}
await toggleSource();
return true;
