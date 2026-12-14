// Glue between the Rust/WASM renderer and the native WebView message port.
(() => {
  const replies = new Map();
  const listeners = new Map();
  let id = 0;
  const emit = (name, payload) => {
    const callbacks = listeners.get(name);
    for (const callback of callbacks || []) callback({ payload });
    return Boolean(callbacks?.size);
  };
  const receive = ({ id, ok, payload }) => {
    const settle = replies.get(id);
    if (!settle) return;
    replies.delete(id);
    settle(ok, payload);
  };
  const invoke = (command, args) => new Promise((resolve, reject) => {
    if (replies.size >= 32) { reject('操作进行中，请稍候'); return; }
    const ticket = ++id;
    replies.set(ticket, (ok, payload) => ok ? resolve(payload) : reject(payload));
    try { window.ipc.postMessage(JSON.stringify({ id: ticket, command, args })); }
    catch (error) { replies.delete(ticket); reject(error); }
  });
  const listen = async (name, callback) => {
    const callbacks = listeners.get(name) || new Set();
    callbacks.add(callback);
    listeners.set(name, callbacks);
    return () => callbacks.delete(callback);
  };
  Object.defineProperty(window, '__METER_NEST__', {
    value: Object.freeze({ invoke, listen, emit, receive }),
  });
  document.addEventListener('contextmenu', event => event.preventDefault(), true);
})();
