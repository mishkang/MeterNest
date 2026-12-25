import init from './meternest_ui.js';

if (window !== parent && document.body.dataset.view === 'settings') {
  const host = parent.__METER_NEST__;
  const subscriptions = [];
  const back = document.getElementById('inline-back');
  const area = document.querySelector('.settings-sections');
  const id = key => document.getElementById(key);
  const tasks = ['back-to-codex-accounts','back-from-workbuddy-legacy','back-from-workbuddy-task'].map(id);
  const task = () => tasks.find(el => !el.parentElement.hidden);
  let listScroll = 0;
  let closing = false;
  window.meterNestLocale = parent.meterNestLocale;
  window.__METER_NEST__ = {
    async invoke(command, args) {
      if (command === 'meternest_settings_ready') {
        // Commit the checked styles with transitions disabled before revealing the frame.
        void document.body.offsetHeight;
        document.body.dataset.ready = 'true';
        window.frameElement.style.visibility = 'visible';
        window.focus();
        return parent.settingsReady(window.frameElement);
      }
      if (command === 'meternest_settings_close') {
        if (closing) return;
        closing = true;
        try {
          await parent.closeInlineSettings();
        } catch (error) {
          closing = false;
          throw error;
        }
        return;
      }
      if (command === 'meternest_codex_accounts') return parent.codexAccountRequest(window.frameElement, args);
      const result = await host.invoke(command, args);
      if (command === 'meternest_settings_read') result.initialPage = window.frameElement.dataset.page;
      return result;
    },
    async listen(name, callback) {
      const unsubscribe = await host.listen(name, callback);
      subscriptions.push(unsubscribe);
      return unsubscribe;
    }
  };
  window.disposeSettings = () => {
    for (const unsubscribe of subscriptions) unsubscribe();
  };
  window.settingsBack = () => {
    const dialog = document.querySelector('dialog[open]');
    const popup = document.querySelector('.mode-button[aria-expanded=true]');
    if (popup) {
      popup.click();
    } else if (document.querySelector('.codex-account-menu:not([hidden])')) {
      document.body.click();
    } else if (dialog) {
      if (dialog.id === 'cp-dialog' && !id('cp-confirm').hidden) id('cp-cancel').click();
      else dialog.close();
    } else if (!id('codex-account-confirm').hidden) {
      id('codex-account-cancel').click();
    } else if (task()) {
      task().click();
    } else {
      host.emit('meternest-settings-closing');
    }
  };
  back.onclick = window.settingsBack;
  window.addEventListener('keydown', event => {
    if (event.key === 'Escape' && !event.defaultPrevented) {
      event.preventDefault();
      window.settingsBack();
    }
  });
  for (const button of tasks) {
    button.addEventListener('click', () => {
      const saved = listScroll;
      const list = id(id('accounts-codex-panel').hidden ? 'saved-workbuddy-accounts' : 'saved-codex-accounts');
      const restore = new MutationObserver(() => {
        restore.disconnect();
        if (!task() && list.offsetWidth) area.scrollTop = saved;
      });
      restore.observe(list, {childList:true});
      queueMicrotask(() => { area.scrollTop = saved; });
      setTimeout(() => restore.disconnect(), 3000);
    });
  }
  const taskObserver = new MutationObserver(() => {
    if (task()) area.scrollTop = 0;
  });
  for (const button of tasks) taskObserver.observe(button.parentElement, {attributes:true, attributeFilter:['hidden']});
  document.addEventListener('click', event => {
    if (!task() && id('codex-accounts-settings').offsetWidth) listScroll = area.scrollTop;
    if (event.target.closest('.settings-tabs button')) area.scrollTop = 0;
  }, true);
  document.addEventListener('contextmenu', event => event.preventDefault());
}

init().catch(error => {
  console.error('MeterNest WebView initialization failed', error);
  if (window !== parent) {
    parent.closeInlineSettings();
    return;
  }
  const status = document.getElementById('status') || document.getElementById('usage');
  if (status) status.textContent = 'MeterNest could not start this window.';
});

// The settings document gets its own WASM instance and DOM, sharing the panel's native port.
if (document.body.dataset.view === 'panel') {
  const gear = document.getElementById('open-settings');
  const bridge = window.__METER_NEST__;
  let frame;
  let generation = 0;
  // The panel outlives the settings iframe when the browser takes focus.
  // Keep one authorization request, never the credentials or a stale account list.
  let login;
  const accounts = args => bridge.invoke('meternest_codex_accounts', args);
  window.codexAccountRequest = async (target, args, request = accounts) => {
    const {action} = args;
    if (action === 'add' || action === 'relogin') {
      if (!login) {
        const task = {cancelling:false};
        login = task;
        task.done = request(args).then(
          result => ({cancelled:!!result.cancelled}),
          error => ({error})
        );
      }
    } else if (action === 'cancel-login') {
      const task = login;
      const accepted = await request(args);
      if (accepted && task) task.cancelling = true;
      return accepted;
    } else if (action === 'list') {
      const catalog = await request(args);
      if (login) catalog.loginState = login.cancelling ? 'cancelling' : 'pending';
      return catalog;
    } else if (action !== 'resume-login') {
      return request(args);
    }
    const task = login;
    if (!task) return request({action:'list'});
    const outcome = await task.done;
    if (!target || target !== frame || target.style.visibility !== 'visible') return {cancelled:true};
    if (login === task) login = null;
    if (outcome.error) throw outcome.error;
    if (outcome.cancelled) return outcome;
    return request({action:'list'});
  };
  async function close() {
    if (!frame) return;
    await bridge.invoke('meternest_inline_settings', {open:false});
    frame.contentWindow.disposeSettings?.();
    frame.remove();
    frame = null;
    for (const item of document.querySelectorAll('[data-settings-inert]')) {
      item.inert = false;
      delete item.dataset.settingsInert;
    }
    if (restoreKeyboardFocus) gear.focus({preventScroll:true});
  }
  let restoreKeyboardFocus = false;
  async function open(event, page = "general") {
    if (frame || gear.disabled) return;
    restoreKeyboardFocus = event?.detail === 0 || event?.type === 'keydown';
    const current = generation;
    gear.disabled = true;
    try {
      const html = await bridge.invoke('meternest_inline_settings', {open:true});
      if (generation !== current) {
        await bridge.invoke('meternest_inline_settings', {open:false});
        return;
      }
      frame = document.createElement('iframe');
      frame.style.visibility = 'hidden';
      frame.id = 'inline-settings';
      frame.title = gear.title;
      frame.dataset.page = page;
      frame.srcdoc = html;
      for (const item of document.body.children) {
        if (!item.inert) {
          item.dataset.settingsInert = '';
          item.inert = true;
        }
      }
      document.body.append(frame);
    } finally {
      gear.disabled = false;
    }
  }
  bridge.listen('panel-hidden', () => {
    generation++;
    restoreKeyboardFocus = false;
    for (const dialog of document.querySelectorAll('dialog[open]')) dialog.close();
    if (!frame) return;
    frame.style.visibility = 'hidden';
    if (frame.contentDocument?.body?.dataset.ready) bridge.emit('meternest-settings-closing');
    else close();
  });
  window.settingsReady = async target => {
    const token = await bridge.invoke('meternest_settings_ready', {page:target.dataset.page});
    if (token == null || target !== frame) return;
    requestAnimationFrame(() => requestAnimationFrame(async () => {
      if (target !== frame || target.style.visibility !== 'visible') return;
      await bridge.invoke('meternest_settings_painted', {generation:token});
      target.dataset.painted = 'true';
    }));
  };
  window.closeInlineSettings = close;
  gear.addEventListener('click', open);
  bridge.listen('open-inline-settings', ({payload}) => {
    const page = payload || 'general';
    if (!frame) return open(null, page);
    frame.dataset.page = page;
    frame.contentDocument?.querySelector('dialog[open]')?.close();
    bridge.emit('meternest-settings-navigate', page);
    if (frame.contentDocument?.body?.dataset.ready) {
      window.settingsReady(frame);
    }
  });
  bridge.listen('settings-back', () => frame?.contentWindow.settingsBack?.());
  document.addEventListener('keydown', event => {
    if (event.metaKey && event.key === ',') {
      event.preventDefault();
      open(event);
    }
  });
}
