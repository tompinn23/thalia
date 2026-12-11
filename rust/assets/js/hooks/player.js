// The player hook for ThaliaWeb.WatchLive: builds the player (assets/js/player) inside its
// element from the data attributes the LiveView renders, and tears it down with the LiveView.
// The player talks to /api/v1 itself; the only message to the LiveView is "next", when the
// up-next countdown ends or the viewer skips to the next episode.
import {createPlayer} from "../player/player"

export default {
  mounted() {
    const d = this.el.dataset
    const item = {
      id: Number(d.itemId),
      startMs: Number(d.startMs),
      durationMs: d.durationMs ? Number(d.durationMs) : null,
      title: d.title,
      subtitle: d.subtitle,
      poster: d.poster,
      backPath: d.back,
      next: d.nextLabel ? {label: d.nextLabel, art: d.nextArt} : null,
    }
    this.player = createPlayer(this.el, item, () => this.pushEvent("next", {}))
  },

  destroyed() {
    this.player.destroy()
  },
}
