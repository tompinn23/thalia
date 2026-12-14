// Shows one slide at a time; each dot's fill is a CSS animation, and when
// it ends the next slide comes. Hovering or focusing pauses the animation,
// which pauses the rotation with it.
export default {
  mounted() {
    this.index = 0
    this.find()
    this.el.addEventListener("click", (event) => {
      const dot = event.target.closest("[data-dot]")
      if (dot) this.go(Number(dot.dataset.dot))
    })
    this.el.addEventListener("animationend", (event) => {
      if (event.target.closest("[data-dot]")) this.go(this.index + 1)
    })
    const pause = (paused) => this.dots.forEach(d =>
      d.firstElementChild.style.animationPlayState = paused ? "paused" : "running")
    this.el.addEventListener("mouseenter", () => pause(true))
    this.el.addEventListener("mouseleave", () => pause(false))
    this.go(0)
  },
  // A patch puts the first slide back, so show the current one again.
  updated() {
    this.find()
    this.go(this.index)
  },
  find() {
    this.slides = [...this.el.querySelectorAll("[data-slide]")]
    this.dots = [...this.el.querySelectorAll("[data-dot]")]
  },
  go(i) {
    if (this.slides.length === 0) return
    this.index = (i + this.slides.length) % this.slides.length
    this.slides.forEach((s, n) => {
      const on = n === this.index
      s.classList.toggle("opacity-100", on)
      s.classList.toggle("opacity-0", !on)
      s.classList.toggle("pointer-events-none", !on)
      s.toggleAttribute("aria-hidden", !on)
    })
    this.dots.forEach((d, n) => {
      const fill = d.firstElementChild
      fill.classList.remove("animate-countdown")
      if (n < this.index) fill.classList.replace("scale-x-0", "scale-x-100")
      if (n >= this.index) fill.classList.replace("scale-x-100", "scale-x-0")
      if (n === this.index) { void fill.offsetWidth; fill.classList.add("animate-countdown") }
    })
  }
}
