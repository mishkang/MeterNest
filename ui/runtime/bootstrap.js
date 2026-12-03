import init from './meternest_ui.js';

init().catch(error => {
  console.error('MeterNest WebView initialization failed', error);
  const status = document.getElementById('status') || document.getElementById('usage');
  if (status) status.textContent = 'MeterNest could not start this window.';
});
