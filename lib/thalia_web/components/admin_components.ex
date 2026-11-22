defmodule ThaliaWeb.AdminComponents do
  @moduledoc """
  Building blocks for the account and admin pages: sections, cards, status
  pills, task cards, and the settings form.
  """
  use Phoenix.Component

  import ThaliaWeb.CoreComponents
  import ThaliaWeb.MediaComponents, only: [progress_bar: 1]

  @doc """
  A titled part of a settings page.

      <.admin_section id="users" title="Users">
        <:actions><.button>Add user</.button></:actions>
        ...
      </.admin_section>
  """
  attr :id, :string, required: true
  attr :title, :string, required: true
  slot :actions
  slot :inner_block, required: true

  def admin_section(assigns) do
    ~H"""
    <section id={@id} class="mx-auto mb-12 max-w-4xl px-[clamp(16px,4vw,48px)]">
      <header class="mb-4 flex flex-wrap items-center justify-between gap-3">
        <h2 class="font-display text-xl">{@title}</h2>

        <div :if={@actions != []} class="flex flex-wrap items-center gap-2">
          {render_slot(@actions)}
        </div>
      </header>

      <div class="space-y-4">{render_slot(@inner_block)}</div>
    </section>
    """
  end

  @doc "A bordered box holding one thing: a library, an account, a form."
  attr :id, :string, default: nil
  attr :muted, :boolean, default: false
  attr :highlight, :boolean, default: false
  attr :rest, :global
  slot :inner_block, required: true

  def admin_card(assigns) do
    ~H"""
    <article
      id={@id}
      class={[
        "border bg-surface p-5",
        if(@highlight, do: "border-accent", else: "border-line"),
        @muted && "opacity-60"
      ]}
      {@rest}
    >
      {render_slot(@inner_block)}
    </article>
    """
  end

  @doc "Muted small text."
  attr :class, :any, default: nil
  slot :inner_block, required: true

  def meta(assigns) do
    ~H"""
    <p class={["text-sm text-muted", @class]}>{render_slot(@inner_block)}</p>
    """
  end

  @doc "An empty state inside a section."
  attr :id, :string, default: nil
  slot :inner_block, required: true

  def empty(assigns) do
    ~H"""
    <p id={@id} class="border border-dashed border-line px-5 py-8 text-center text-sm text-muted">
      {render_slot(@inner_block)}
    </p>
    """
  end

  @doc "A scan's status as a coloured pill."
  attr :status, :atom, required: true
  attr :title, :string, default: nil

  def status_pill(assigns) do
    ~H"""
    <span
      title={@title}
      class={[
        "inline-block px-2 py-0.5 text-xs font-semibold",
        @status in [:queued, :running] && "bg-accent/20 text-accent",
        @status == :completed && "bg-emerald-500/15 text-emerald-300",
        @status in [:failed, :cancelled] && "bg-danger/15 text-danger"
      ]}
    >
      {@status}
    </span>
    """
  end

  @doc "One background task: what it is, how far, and what went wrong."
  attr :kind, :string, required: true
  attr :title, :string, required: true
  attr :meta, :string, default: nil
  attr :bar, :any, default: false, doc: "false for no bar, nil for an indeterminate one, or 0..1"
  attr :error, :string, default: nil
  slot :action
  slot :inner_block

  def task_card(assigns) do
    ~H"""
    <article class="border border-line bg-surface p-4">
      <header class="flex flex-wrap items-baseline gap-x-3 gap-y-1">
        <span class="text-xs font-semibold uppercase tracking-wide text-accent">{@kind}</span>
        <h3 class="font-semibold">{@title}</h3>
        <span :if={@meta} class="ml-auto text-sm text-muted">{@meta}</span> {render_slot(@action)}
      </header>
      <.progress_bar :if={@bar != false} value={@bar} class="mt-3" /> {render_slot(@inner_block)}
      <p :if={@error} class="mt-2 text-sm text-danger">{@error}</p>
    </article>
    """
  end

  @doc """
  Edits a list of `Thalia.Server.Setting`s in one form. Submits
  `"save_settings"` with `%{"settings" => %{key => value}}`.
  """
  attr :id, :string, required: true
  attr :settings, :list, required: true

  def settings_form(assigns) do
    ~H"""
    <.empty :if={@settings == []} id={"#{@id}-empty"}>No settings to show yet.</.empty>

    <.form
      :if={@settings != []}
      for={%{}}
      as={:settings}
      id={@id}
      phx-submit="save_settings"
      class="border border-line bg-surface p-5"
    >
      <p :if={Enum.any?(@settings, & &1.pending_restart)} class="mb-4 text-sm text-accent">
        Restart calliope for these to take effect: {@settings
        |> Enum.filter(& &1.pending_restart)
        |> Enum.map_join(", ", & &1.label)}.
      </p>

      <div :for={s <- @settings} class="mb-2">
        <.input
          :if={s.type == :bool}
          type="checkbox"
          name={"settings[#{s.key}]"}
          id={"setting-#{s.key}"}
          label={s.label}
          value={s.value || s.default_value}
          disabled={s.source == :locked}
        />
        <.input
          :if={s.type != :bool}
          type={if s.type == :int, do: "number", else: "text"}
          name={"settings[#{s.key}]"}
          id={"setting-#{s.key}"}
          label={s.label}
          value={s.value}
          placeholder={s.default_value}
          min={s.min}
          max={s.max}
          disabled={s.source == :locked}
        />
        <p class="-mt-2 mb-3 text-xs text-muted">
          {s.help}{if s.type == :origins, do: " Comma separated."}{if s.restart,
            do: " Takes effect after a restart."}{if s.source == :locked,
            do: " Set when the server started; can't be changed here."}
        </p>
      </div>
      <.button variant="primary" phx-disable-with="Saving…">Save</.button>
    </.form>
    """
  end
end
