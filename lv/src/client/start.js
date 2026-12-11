// A page script loaded before this one may set window.lvHooks.
const liveSocket = new LiveView.LiveSocket("/live", Phoenix.Socket, {hooks: window.lvHooks || {}});
liveSocket.connect();
