defmodule ThaliaWeb.DeviceLive do
  @moduledoc """
  What this browser can play. A colocated hook asks the browser's media
  stack (`canPlayType` and `MediaSource.isTypeSupported`) and pushes the
  answers to the server, which renders them.
  """
  use ThaliaWeb, :live_view

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title="This device">
        <:meta>What this browser can play, without the server converting it.</:meta>
      </.page_header>

      <div id="device-probe" phx-hook=".DeviceProbe" class="px-[clamp(16px,4vw,48px)]">
        <p :if={!@report} class="text-sm text-muted">Probing this browser…</p>
        <div :if={@report} id="device-report" class="grid max-w-3xl gap-6 sm:grid-cols-2">
          <div :for={{group, rows} <- @report} class="border border-line bg-surface">
            <h2 class="border-b border-line px-4 py-2 font-semibold">{group}</h2>
            <ul class="divide-y divide-line text-sm">
              <li :for={{name, ok} <- rows} class="flex justify-between px-4 py-2">
                <span>{name}</span>
                <span class={if ok, do: "text-emerald-300", else: "text-muted"}>
                  {if ok, do: "Yes", else: "No"}
                </span>
              </li>
            </ul>
          </div>
        </div>
      </div>

      <script :type={Phoenix.LiveView.ColocatedHook} name=".DeviceProbe">
        const TYPES = {
          "Video": {
            "H.264": 'video/mp4; codecs="avc1.640028"',
            "HEVC": 'video/mp4; codecs="hvc1.1.6.L120.90"',
            "HEVC Main 10": 'video/mp4; codecs="hvc1.2.4.L153.B0"',
            "AV1": 'video/mp4; codecs="av01.0.08M.08"',
            "VP9": 'video/webm; codecs="vp9"',
          },
          "Audio": {
            "AAC": 'audio/mp4; codecs="mp4a.40.2"',
            "AC-3": 'audio/mp4; codecs="ac-3"',
            "E-AC-3": 'audio/mp4; codecs="ec-3"',
            "Opus": 'audio/webm; codecs="opus"',
            "FLAC": 'audio/mp4; codecs="flac"',
            "MP3": "audio/mpeg",
          },
          "Containers and streaming": {
            "MP4": "video/mp4",
            "WebM": "video/webm",
            "Matroska": "video/x-matroska",
            "HLS (native)": "application/vnd.apple.mpegurl",
          },
        }
        export default {
          mounted() {
            const video = document.createElement("video")
            const mse = window.ManagedMediaSource || window.MediaSource
            const can = (t) => video.canPlayType(t) !== "" || !!mse?.isTypeSupported?.(t)
            const report = Object.entries(TYPES).map(([group, types]) =>
              [group, Object.entries(types).map(([name, type]) => [name, can(type)])])
            report.push(["Browser", [["Media Source Extensions", !!mse]]])
            this.pushEvent("probed", {report})
          }
        }
      </script>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    {:ok, assign(socket, page_title: "This device", report: nil)}
  end

  @impl true
  def handle_event("probed", %{"report" => report}, socket) do
    {:noreply, assign(socket, :report, report)}
  end
end
