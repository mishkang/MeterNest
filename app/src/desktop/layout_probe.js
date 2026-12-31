const provider = 'EXPECTED_PROVIDER';
const height = EXPECTED_HEIGHT;
const single = EXPECTED_SINGLE;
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
check('tabs and top gap', rect(card).top - rect(q('#overview-header')).bottom, 50);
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
check('visible tabs', document.querySelectorAll('.provider-tabs button:not([hidden])').length, single ? 2 : 3);
const accounts = q('#tab-accounts');
check('tabs aligned', rect(accounts).top, rect(q('#tab-'+provider)).top);
check('tab within panel', rect(accounts).right <= rect(document.body).right, true);
accounts.click();
await wait(() => q('#inline-settings')?.contentDocument?.body?.dataset.ready);
const accountDoc = q('#inline-settings').contentDocument;
const accountEl = id => accountDoc.getElementById(id);
check('account header', accountEl('account-header').offsetHeight, 96);
const onlyWorkBuddy = single && provider === 'workbuddy';
check('source selector height', accountDoc.querySelector('.account-source').offsetHeight, single ? 0 : 35);
check('default Codex list hidden', accountEl('accounts-codex-panel').hidden, onlyWorkBuddy);
check('default Codex tab', accountEl('accounts-codex').getAttribute('aria-pressed'), String(!onlyWorkBuddy));
check('initial WorkBuddy list hidden', accountEl('accounts-workbuddy-panel').hidden, !onlyWorkBuddy);
if (single) accountEl('accounts-'+(onlyWorkBuddy?'codex':'workbuddy')).click();
else if (provider === 'workbuddy') accountEl('accounts-workbuddy').click();
const heading = accountEl('accounts-'+provider+'-panel').querySelector('.group-heading');
check('sticky heading offset', accountDoc.defaultView.getComputedStyle(heading).top, single ? '0px' : '37px');
const scrollArea = accountDoc.querySelector('.settings-sections');
const sample = accountDoc.createElement('div');
for (let i=0; i<8; i++) {
    const card = accountDoc.createElement('div');
    card.style.height = '150px';
    card.textContent = 'Test account '+i;
    sample.append(card);
}
heading.after(sample);
const readTime = heading.querySelector('.account-read-time');
if (readTime.hidden) {
    readTime.hidden = false;
    readTime.textContent = '上次读取：12/31 10:57';
}
const titleY = rect(heading.querySelector('h2')).top;
const checkTitleSpacing = () => {
    const boundary = single ? accountEl('account-header') : accountDoc.querySelector('.account-source');
    const title = rect(heading.querySelector('.account-group-title'));
    check('account title left inset', rect(heading.querySelector('h2')).left - rect(heading).left, 6);
    check('account timestamp right inset', rect(heading).right - rect(readTime).right, 12);
    check('account title top gap', title.top - rect(boundary).bottom, 10);
    check('account title bottom gap', rect(heading).bottom - title.bottom, 10);
};
checkTitleSpacing();
for (const offset of [75, 155, scrollArea.scrollHeight]) {
    scrollArea.scrollTop = offset;
    check('account list scrolled', scrollArea.scrollTop > 0, true);
    checkTitleSpacing();
    check('fixed account title', rect(heading.querySelector('h2')).top, titleY);
    const edge = single ? rect(scrollArea).top : rect(accountDoc.querySelector('.account-source')).bottom;
    check('account header covers list', rect(heading).top, edge);
    check('no card behind top edge', sample.contains(accountDoc.elementFromPoint(rect(heading).left+12, edge+1)), false);
}
scrollArea.scrollTop = 0;
sample.remove();
check('selected account list', accountEl('accounts-'+provider+'-panel').hidden, false);
check('account tab active',accountEl('tab-accounts').getAttribute('aria-selected'),'true');
check('account tab alignment',rect(accountEl('tab-accounts')).left,rect(accounts).left - rect(document.body).left);
for (const name of ['codex','workbuddy']) {
    for (const action of ['refresh-'+name+'-accounts','add-'+name+'-account']) {
        const button = accountEl(action);
        check(action+' height',button.offsetHeight,name===provider?28:0);
        if(name===provider) {
            check(action+' shadow',getComputedStyle(button).boxShadow,'none');
            check(action+' border',getComputedStyle(button).border,refreshStyle.border);
        }
    }
}
const activeTab = accountEl('tab-accounts');
check('selected tab shadow', getComputedStyle(activeTab).boxShadow, 'none');
check('selected tab alignment', rect(activeTab).top, rect(accounts).top - rect(document.body).top);
check('account heading visible', accountEl('saved-'+provider+'-accounts').offsetWidth > 0, true);
check('settings header hidden', accountDoc.querySelector('.sidebar').offsetHeight, 0);
check('account controls visible', accountEl('open-settings').disabled, false);
accountEl('tab-'+provider).click();
await wait(() => !q('#inline-settings'));
check('return from accounts', document.body.offsetHeight,664);
check('return selection',q('#tab-'+provider).getAttribute('aria-selected'),'true');
accounts.click();
await wait(() => q('#inline-settings')?.contentDocument?.body?.dataset.ready);
const second = q('#inline-settings').contentDocument;
check('default list on re-entry', second.getElementById('accounts-codex-panel').hidden, onlyWorkBuddy);
second.querySelector('#open-settings').click();
await wait(() => !second.querySelector('#general-settings').hidden);
check('gear hides accounts', second.querySelector('#account-header').offsetHeight, 0);
second.querySelector('#inline-back').click();
await wait(() => !q('#inline-settings'));
gear.dispatchEvent(new MouseEvent('click', {bubbles:true, detail:1}));
await wait(() => q('#inline-settings')?.contentDocument?.body?.dataset.ready);
const frame = q('#inline-settings');
const settings = frame.contentDocument;
check('embedded width', frame.offsetWidth, 386);
check('embedded height', frame.offsetHeight, height);
check('embedded theme', settings.documentElement.dataset.theme, 'fjord');
check('settings loaded', !!settings.querySelector('dialog[open]'), false);
check('settings navigation', settings.querySelectorAll('.settings-tabs button').length, 3);
const intervals = page => Array.from(page.querySelectorAll('.refresh-inputs input'), el => el.value).join();
check('legacy intervals on open', intervals(settings), '1,3,5,5,10,30');
const area = settings.querySelector('.settings-sections');
area.scrollTop = area.scrollHeight;
check('settings scroll', area.scrollTop > 0, true);
check('language reachable', rect(settings.querySelector('#language')).bottom <= rect(area).bottom, true);
settings.querySelector('#tab-network').click();
const listField = settings.querySelector(codex ? '#refresh-codexList' : '#refresh-workbuddyList');
listField.focus();
listField.value = '12';
listField.dispatchEvent(new frame.contentWindow.Event('input', {bubbles:true}));
listField.blur();
check('valid list interval', listField.getAttribute('aria-invalid'), 'false');
const expectedIntervals = codex ? '1,3,12,5,10,30' : '1,3,5,12,10,30';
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
    check('intervals after reopening settings', intervals(page), expectedIntervals);
    const other = page.querySelector(codex ? '#source-workbuddy' : '#source-codex');
    const wasEnabled = other.checked;
    other.click();
    await wait(() => document.body.classList.contains('single-provider') === wasEnabled);
    check('height while editing sources', q('#inline-settings').offsetHeight, height);
    page.querySelector('#inline-back').click();
    await wait(() => !q('#inline-settings') && document.body.offsetHeight === 664);
    check('card after source edit', card.offsetHeight, 205);
    check('history after source edit', history.offsetHeight, 329);
}
if (!codex) {
    await toggleSource();
    return true;
}
const currentRows = group.querySelectorAll('.record');
const recordDivider = getComputedStyle(currentRows[1]);
check('record divider keeps rail clear', recordDivider.boxShadow, 'none');
check('record divider starts after rail', recordDivider.backgroundImage.includes('linear-gradient'), true);
currentRows[0].click();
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
check('approximate or missing arrival', factValues[1].textContent, single ? '12/30 16:00 左右' : '--');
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
for (const [id, first, label, arrival] of [
    ['2137685978311720999', '12/29 07:03', '到账时间', '12/29 07:30'],
    ['2137714741552595054', '12/29 08:58', '预计到账', single ? '待公布' : '12/30 16:00 前'],
]) {
    q('#records [data-record-id="' + id + '"]').click();
    check('first announcement', q('#record-first-announcement').textContent, first);
    check('arrival label', q('#record-arrival-label').textContent, label);
    const value = q('#record-arrival');
    check('arrival', value.textContent, arrival);
    check('arrival fits', value.offsetHeight <= 20 && value.scrollWidth <= value.clientWidth, true);
    q('#record-back').click();
}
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
