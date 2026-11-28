defmodule ThaliaWeb.AccountLive.Playback do
  @moduledoc """
  Audio and subtitle language preferences. Each language list is a few
  selects named `audio[]` / `subtitles[]`, so the params arrive as lists.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Preferences

  @choices 3

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title="Account" />
      <.admin_section id="playback" title="Playback">
        <.form
          for={@form}
          id="playback-form"
          phx-submit="save"
          class="border border-line bg-surface p-5"
        >
          <fieldset class="mb-4">
            <legend class="mb-1 text-xs font-semibold uppercase tracking-wide text-muted">
              Audio language
            </legend>
            <div class="grid gap-2 sm:grid-cols-3">
              <.input
                :for={i <- 0..(@choices - 1)}
                type="select"
                name="prefs[audio_languages][]"
                id={"audio-#{i}"}
                options={@language_options}
                prompt={if i == 0, do: "No preference", else: "—"}
                value={Enum.at(@prefs.audio_languages, i)}
              />
            </div>
            <.meta class="text-xs">
              The first of these a video has is played. Otherwise it plays its usual track.
            </.meta>
          </fieldset>

          <fieldset class="mb-4">
            <legend class="mb-1 text-xs font-semibold uppercase tracking-wide text-muted">
              Subtitle language
            </legend>
            <div class="grid gap-2 sm:grid-cols-3">
              <.input
                :for={i <- 0..(@choices - 1)}
                type="select"
                name="prefs[subtitle_languages][]"
                id={"subtitles-#{i}"}
                options={@language_options}
                prompt={if i == 0, do: "No preference", else: "—"}
                value={Enum.at(@prefs.subtitle_languages, i)}
              />
            </div>
          </fieldset>

          <.input
            field={@form[:subtitle_mode]}
            type="select"
            label="Show subtitles"
            options={Preferences.subtitle_modes()}
          />
          <.meta class="-mt-2 mb-4 text-xs">
            Applies when you haven't picked a track yourself while watching.
          </.meta>
          <.button variant="primary" phx-disable-with="Saving…">Save</.button>
        </.form>
      </.admin_section>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    prefs = Preferences.get_playback(socket.assigns.current_scope)

    {:ok,
     socket
     |> assign(page_title: "Playback", prefs: prefs, choices: @choices)
     |> assign(:language_options, Enum.map(Preferences.languages(), &{&1, &1}))
     |> assign(:form, to_form(%{"subtitle_mode" => prefs.subtitle_mode}, as: :prefs))}
  end

  @impl true
  def handle_event("save", %{"prefs" => params}, socket) do
    # Blank selects come through as "": drop them, and any repeats.
    clean = fn list -> list |> List.wrap() |> Enum.reject(&(&1 == "")) |> Enum.uniq() end

    attrs = %{
      audio_languages: clean.(params["audio_languages"]),
      subtitle_languages: clean.(params["subtitle_languages"]),
      subtitle_mode: params["subtitle_mode"]
    }

    case Preferences.save_playback(socket.assigns.current_scope, attrs) do
      {:ok, prefs} -> {:noreply, socket |> assign(:prefs, prefs) |> put_flash(:info, "Saved.")}
      {:error, reason} -> {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end
end
