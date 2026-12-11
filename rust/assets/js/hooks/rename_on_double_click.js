export default {
  mounted() {
    this.el.addEventListener("dblclick", () =>
      this.pushEvent("start_rename", {id: Number(this.el.dataset.libraryId)})
    )
  }
}
