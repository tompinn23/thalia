// The browser side of the web UI (src/web/live): the hooks the pages use and the progress bar.
// lv's own scripts, loaded after this one, connect the LiveSocket with window.lvHooks.
import "../vendor/phoenix_html"
import topbar from "../vendor/topbar"
import DeviceProbe from "./hooks/device_probe"
import Hero from "./hooks/hero"
import Player from "./hooks/player"
import RenameOnDoubleClick from "./hooks/rename_on_double_click"
import SelectOnMount from "./hooks/select_on_mount"

window.lvHooks = {DeviceProbe, Hero, Player, RenameOnDoubleClick, SelectOnMount}

// Show progress bar on live navigation and form submits
topbar.config({barColors: {0: "#b86aa5"}, shadowColor: "rgba(0, 0, 0, .3)"})
window.addEventListener("phx:page-loading-start", _info => topbar.show(300))
window.addEventListener("phx:page-loading-stop", _info => topbar.hide())

// The flash of a page load is outside the LiveView: a click, or moving to another page,
// removes it.
const dismiss = elements => elements.forEach(element => element.remove())
window.addEventListener("click", e => dismiss([e.target.closest("[data-dismiss]")].filter(Boolean)))
window.addEventListener("phx:page-loading-start", e => {
  if (e.detail.kind === "redirect") dismiss(document.querySelectorAll("[data-dismiss]"))
})
