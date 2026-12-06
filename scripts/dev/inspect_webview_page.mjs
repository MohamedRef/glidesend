// Development aid: reads the GlideSend page inside the Android WebView over the DevTools
// protocol. Needs an APK built with GLIDESEND_WEBVIEW_DEBUG=1, then:
//   adb forward tcp:9333 localabstract:webview_devtools_remote_$(adb shell pidof dev.glidesend.app)
//   node scripts/dev/inspect_webview_page.mjs 9333 [extra JS expressions...]
const port = process.argv[2];
const extra = process.argv.slice(3);
const pages = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = pages.find((p) => p.type === 'page') ?? pages[0];
if (!page) throw new Error('no page');
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((r, e) => { ws.onopen = r; ws.onerror = e; });
let id = 0;
const pending = new Map();
ws.onmessage = (m) => {
  const msg = JSON.parse(m.data);
  if (msg.id && pending.has(msg.id)) { pending.get(msg.id)(msg); pending.delete(msg.id); }
};
const evaluate = (expression) => new Promise((resolve) => {
  const n = ++id;
  pending.set(n, (msg) => resolve(msg.result?.result?.value ?? JSON.stringify(msg.result ?? msg.error)));
  ws.send(JSON.stringify({ id: n, method: 'Runtime.evaluate', params: { expression, awaitPromise: true, returnByValue: true } }));
});

const state = `JSON.stringify({
  visibility: document.visibilityState,
  queued: window.interpreter?.queuedBytes?.length,
  lastApplied: window.interpreter?.lastAppliedEdit,
  socket: window.interpreter?.edits?.readyState,
  socketUrl: window.interpreter?.edits?.url,
  headless: window.interpreter?.headless,
})`;
const raf = `new Promise(r => { const t = setTimeout(() => r('raf did NOT fire in 2 s'), 2000);
  requestAnimationFrame(() => { clearTimeout(t); r('raf fired'); }); })`;
console.log('state:', await evaluate(state));
console.log('raf:  ', await evaluate(raf));
for (const e of extra) console.log(`${e} =>`, await evaluate(e));
ws.close();
