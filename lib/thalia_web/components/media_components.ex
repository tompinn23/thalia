defmodule ThaliaWeb.MediaComponents do
  @moduledoc """
  calliope's browsing UI: artwork, poster and continue-watching cards, media
  rows, the home page banner, show and movie headers, and episode rows.

  Imported everywhere through `ThaliaWeb.html_helpers/0`.
  """
  use Phoenix.Component
  use Gettext, backend: ThaliaWeb.Gettext

  import ThaliaWeb.CoreComponents
  import ThaliaWeb.MediaHelpers

  alias Phoenix.LiveView.JS
  alias Thalia.Media.Item

  @poster_width 160
  @continue_width 300
  @episode_width 320

  ## Small pieces

  @doc "A round initial, for an account."
  attr :name, :string, required: true
  attr :class, :any, default: "size-8 text-sm"

  def avatar(assigns) do
    ~H"""
    <span
      class={[
        "grid shrink-0 place-items-center rounded-full bg-accent font-bold text-accent-ink",
        @class
      ]}
      aria-hidden="true"
    >
      {@name |> String.first() |> String.upcase()}
    </span>
    """
  end

  @doc "A small label: `<.tag>admin</.tag>`, `<.tag variant=\"accent\">`."
  attr :variant, :string, default: "plain", values: ~w(plain accent danger)
  slot :inner_block, required: true

  def tag(assigns) do
    ~H"""
    <span class={[
      "inline-block border px-1.5 py-px text-xs font-semibold",
      @variant == "plain" && "border-line text-muted",
      @variant == "accent" && "border-accent/60 text-accent",
      @variant == "danger" && "border-danger/60 text-danger"
    ]}>
      {render_slot(@inner_block)}
    </span>
    """
  end

  @doc """
  A message in place of a page's content: nothing found, an error, an empty
  library ...
  """
  attr :title, :string, required: true
  attr :id, :string, default: "notice"
  slot :inner_block

  def notice(assigns) do
    ~H"""
    <section id={@id} class="mx-auto max-w-xl px-6 py-24 text-center">
      <h1 class="font-display text-2xl">{@title}</h1>
      <div :if={@inner_block != []} class="mt-3 space-y-4 text-muted">
        {render_slot(@inner_block)}
      </div>
    </section>
    """
  end

  @doc "A page's title, a line under it, and optional actions."
  attr :title, :string, required: true
  slot :meta
  slot :actions

  def page_header(assigns) do
    ~H"""
    <header class="px-[clamp(16px,4vw,48px)] pt-6 pb-6">
      <h1 class="font-display text-3xl">{@title}</h1>
      <p :if={@meta != []} class="mt-1 text-sm text-muted">{render_slot(@meta)}</p>
      <div :if={@actions != []} class="mt-4 flex flex-wrap items-center gap-2">
        {render_slot(@actions)}
      </div>
    </header>
    """
  end

  @doc """
  A thin progress bar. `value` is 0..1; nil draws an indeterminate bar.
  """
  attr :value, :any, default: nil
  attr :label, :string, default: nil
  attr :class, :any, default: nil

  def progress_bar(assigns) do
    ~H"""
    <div
      class={["h-1 w-full overflow-hidden bg-white/15", @class]}
      role="progressbar"
      aria-label={@label}
      aria-valuemin="0"
      aria-valuemax="100"
      aria-valuenow={@value && round(@value * 100)}
    >
      <div
        :if={@value}
        class="h-full bg-accent transition-[width] duration-500"
        style={"width: #{@value * 100}%"}
      />
      <div :if={!@value} class="h-full w-1/3 animate-pulse bg-accent/70" />
    </div>
    """
  end

  @doc "An item's artwork, or its initials when it has none of that kind."
  attr :item, Item, required: true
  attr :kind, :atom, required: true
  attr :width, :integer, required: true
  attr :class, :any, default: nil

  def artwork(assigns) do
    assigns = assign(assigns, :src, image_url(assigns.item, assigns.kind, assigns.width))

    ~H"""
    <img
      :if={@src}
      src={@src}
      srcset={"#{@src} 1x, #{image_url(@item, @kind, @width * 2)} 2x"}
      alt=""
      loading="lazy"
      decoding="async"
      class={["object-cover", @class]}
    />
    <div
      :if={!@src}
      class={[
        "grid place-items-center bg-gradient-to-br from-surface-2 to-line font-display text-2xl text-muted/70",
        @class
      ]}
      aria-hidden="true"
    >
      {initials(@item.title)}
    </div>
    """
  end

  @doc "The play button over a card's artwork; the rest of the card opens its page."
  attr :navigate, :string, required: true
  attr :label, :string, required: true

  def play_link(assigns) do
    ~H"""
    <.link
      navigate={@navigate}
      aria-label={@label}
      class="absolute inset-0 grid place-items-center bg-black/40 opacity-0 transition duration-200 group-hover:opacity-100 focus-visible:opacity-100"
    >
      <span class="grid size-12 place-items-center rounded-full bg-accent text-accent-ink shadow-lg transition group-hover:scale-105">
        <.icon name="hero-play-solid" class="size-6 translate-x-px" />
      </span>
    </.link>
    """
  end

  ## Cards

  @doc "A poster with its title: a movie, show or season; an audiobook's square cover."
  attr :item, Item, required: true
  attr :id, :string, default: nil

  def poster_card(assigns) do
    assigns =
      assigns
      |> assign(:width, @poster_width)
      |> assign(:progress, progress(assigns.item))
      |> assign(:href, item_path(assigns.item))
      |> assign(:play, play_path(assigns.item))

    ~H"""
    <article id={@id} class="group w-40" title={@item.overview || @item.title}>
      <div class={[
        "relative overflow-hidden bg-surface-2 ring-accent/0 transition group-hover:ring-2 group-hover:ring-accent/70",
        if(@item.type == :audiobook, do: "aspect-square", else: "aspect-[2/3]")
      ]}>
        <.artwork item={@item} kind={:poster} width={@width} class="size-full" />
        <span
          :if={@item.watch && @item.watch.played}
          class="absolute top-1.5 right-1.5 grid size-6 place-items-center rounded-full bg-accent text-accent-ink"
          title={if @item.type == :audiobook, do: "Finished", else: "Watched"}
        >
          <.icon name="hero-check-micro" class="size-4" />
        </span>
        <.progress_bar :if={@progress} value={@progress} class="absolute inset-x-0 bottom-0" />
        <.play_link :if={@play} navigate={@play} label={"Play #{@item.title}"} />
      </div>
      <h3 class="mt-2 truncate text-sm font-semibold">
        <.link :if={@href} navigate={@href} class="hover:text-accent">{@item.title}</.link>
        <span :if={!@href}>{@item.title}</span>
      </h3>
      <p class="truncate text-xs text-muted">{item_subtitle(@item)}</p>
    </article>
    """
  end

  @doc """
  A movie, episode or audiobook to resume, or the next episode of a show being watched. A
  book's square cover sits on a blurred copy of itself.
  """
  attr :entry, :map, required: true, doc: "a Thalia.Media.watch_entry"

  def continue_card(assigns) do
    %{item: item, show: show} = assigns.entry
    episode? = item.type == :episode

    {art_item, art_kind} =
      Enum.find(
        [{item, :thumb}, {show, :backdrop}, {item, :backdrop}, {show, :thumb}],
        {show || item, :backdrop},
        fn {i, kind} -> i && kind in i.images end
      )

    detail =
      cond do
        item.type == :audiobook -> item.author || ""
        not episode? -> if(item.year, do: to_string(item.year), else: "")
        episode_label(item) == "" -> item.title
        true -> "#{episode_label(item)} · #{item.title}"
      end

    assigns =
      assign(assigns,
        item: item,
        title: if(episode?, do: (show && show.title) || item.title, else: item.title),
        detail: detail,
        art_item: art_item,
        art_kind: art_kind,
        width: @continue_width,
        progress: progress(item),
        href: item_path(show || item) || "/watch/#{item.id}",
        play: play_path(item) || "/watch/#{item.id}",
        book?: item.type == :audiobook and :poster in item.images
      )

    ~H"""
    <article class="group w-[300px]">
      <div class="relative aspect-video overflow-hidden bg-surface-2 transition group-hover:ring-2 group-hover:ring-accent/70">
        <%= if @book? do %>
          <.artwork
            item={@item}
            kind={:poster}
            width={160}
            class="absolute inset-0 size-full scale-110 opacity-60 blur-xl"
          />
          <.artwork
            item={@item}
            kind={:poster}
            width={@width}
            class="relative mx-auto h-full w-auto aspect-square shadow-2xl shadow-black/60"
          />
        <% else %>
          <.artwork item={@art_item} kind={@art_kind} width={@width} class="size-full" />
        <% end %>
        <.progress_bar :if={@progress} value={@progress} class="absolute inset-x-0 bottom-0" />
        <span
          :if={!@progress}
          class="absolute top-2 left-2 bg-accent px-1.5 py-0.5 text-xs font-bold text-accent-ink"
        >
          Next up
        </span>
        <.play_link navigate={@play} label={"Play #{@title}"} />
      </div>
      <h3 class="mt-2 truncate text-sm font-semibold">
        <.link navigate={@href} class="hover:text-accent">{@title}</.link>
      </h3>
      <p class="flex justify-between gap-2 text-xs text-muted">
        <span class="truncate">{@detail}</span>
        <span :if={time_left(@item)} class="shrink-0">{time_left(@item)}</span>
      </p>
    </article>
    """
  end

  @doc "A collection or playlist: up to four covers, its name and size."
  attr :list, :map, required: true
  attr :href, :string, required: true

  def list_card(assigns) do
    ~H"""
    <article class="group w-40">
      <div class="grid aspect-square grid-cols-2 gap-px overflow-hidden bg-line transition group-hover:ring-2 group-hover:ring-accent/70">
        <img
          :for={id <- Enum.take(@list.cover_item_ids, 4)}
          src={"/media/items/#{id}/images/poster?width=160"}
          alt=""
          loading="lazy"
          class="size-full bg-surface-2 object-cover"
        />
        <span
          :for={_ <- 1..max(4 - length(@list.cover_item_ids), 0)//1}
          class="bg-surface-2"
        />
      </div>
      <h3 class="mt-2 truncate text-sm font-semibold">
        <.link navigate={@href} class="hover:text-accent">{@list.name}</.link>
      </h3>
      <p class="text-xs text-muted">
        {pluralize(@list.item_count, "item")}{if @list.source == :tmdb, do: " · TMDB"}
      </p>
    </article>
    """
  end

  ## Rows

  @doc "A titled, sideways-scrolling row of posters."
  attr :id, :string, required: true
  attr :title, :string, required: true
  attr :items, :list, required: true
  attr :see_all, :string, default: nil
  attr :empty, :string, default: "Nothing here yet."

  def media_row(assigns) do
    ~H"""
    <section id={@id} class="mt-8">
      <header class="flex items-baseline justify-between px-[clamp(16px,4vw,48px)]">
        <h2 class="font-display text-lg">{@title}</h2>
        <.link
          :if={@see_all}
          navigate={@see_all}
          class="text-sm text-muted transition hover:text-accent"
        >
          See all
        </.link>
      </header>
      <p :if={@items == []} class="px-[clamp(16px,4vw,48px)] py-6 text-sm text-muted">{@empty}</p>
      <ul
        :if={@items != []}
        class="scroller mt-2 flex gap-4 overflow-x-auto px-[clamp(16px,4vw,48px)] pt-1 pb-3"
      >
        <li :for={item <- @items} class="shrink-0"><.poster_card item={item} /></li>
      </ul>
    </section>
    """
  end

  attr :entries, :list, required: true

  def continue_row(assigns) do
    books = Enum.count(assigns.entries, &(&1.item.type == :audiobook))

    title =
      cond do
        books == 0 -> "Continue watching"
        books == length(assigns.entries) -> "Continue listening"
        true -> "Pick up where you left off"
      end

    assigns = assign(assigns, :title, title)

    ~H"""
    <section id="continue-watching" class="mt-8">
      <h2 class="px-[clamp(16px,4vw,48px)] font-display text-lg">{@title}</h2>
      <ul class="scroller mt-2 flex gap-4 overflow-x-auto px-[clamp(16px,4vw,48px)] pt-1 pb-3">
        <li :for={entry <- @entries} class="shrink-0"><.continue_card entry={entry} /></li>
      </ul>
    </section>
    """
  end

  ## Banners

  @doc """
  The big banner at the top of a movie or show page: backdrop, logo or title (and the
  original title when it differs), certification, each site's rating, facts, status,
  overview, and an `:actions` slot for the buttons, followed by a Trailer link.
  """
  attr :item, Item, required: true
  attr :id, :string, default: "item-hero"
  slot :meta
  slot :actions
  slot :inner_block

  def item_hero(assigns) do
    ~H"""
    <section id={@id} class="relative -mt-16 flex min-h-[70vh] items-end">
      <%!-- Only the backdrop is clipped: the actions' menu opens past the hero's bottom. --%>
      <div class="absolute inset-0 overflow-hidden">
        <.artwork
          :if={:backdrop in @item.images}
          item={@item}
          kind={:backdrop}
          width={1920}
          class="absolute inset-0 size-full"
        />
        <div class="absolute inset-0 bg-gradient-to-t from-bg via-bg/70 to-bg/10" />
        <div class="absolute inset-0 bg-gradient-to-r from-bg/90 via-bg/30 to-transparent" />
      </div>
      <div class="relative max-w-2xl px-[clamp(16px,4vw,48px)] pt-32 pb-10">
        <h1 class="font-display text-4xl leading-tight md:text-5xl">
          <img
            :if={:logo in @item.images}
            src={image_url(@item, :logo, 480)}
            alt={@item.title}
            class="max-h-32 max-w-md"
          />
          <span :if={:logo not in @item.images}>{@item.title}</span>
        </h1>
        <p
          :if={@item.original_title && @item.original_title != @item.title}
          id={"#{@id}-original-title"}
          class="mt-2 text-sm text-muted italic"
        >
          {@item.original_title}
        </p>
        <p class="mt-3 flex flex-wrap items-center gap-x-3 gap-y-1 text-sm text-muted">
          <span :if={@item.content_rating} id={"#{@id}-content-rating"}>
            <.tag>{@item.content_rating}</.tag>
          </span>
          <span :if={@item.ratings == [] and @item.rating} class="text-accent">
            ★ {:erlang.float_to_binary(@item.rating / 1, decimals: 1)}
          </span>
          <span
            :for={{site, score} <- Enum.map(@item.ratings, &rating_label/1)}
            id={"#{@id}-rating-#{site |> String.downcase() |> String.replace(" ", "-")}"}
            title={"#{site}: #{score}"}
          >
            <span class="font-semibold text-ink/80">{site}</span> {score}
          </span>
          {render_slot(@meta)}
          <span :if={@item.status} id={"#{@id}-status"}>{status_label(@item.status)}</span>
          <span :if={@item.watch && @item.watch.played}>✓ Watched</span>
        </p>
        <ul :if={@item.genres != []} class="mt-3 flex flex-wrap gap-2">
          <li :for={genre <- Enum.take(@item.genres, 4)}>
            <.tag>{genre}</.tag>
          </li>
        </ul>
        <p :if={@item.overview} class="mt-4 leading-relaxed text-ink/90">{@item.overview}</p>
        {render_slot(@inner_block)}
        <div
          :if={@actions != [] or @item.trailer_url}
          class="mt-6 flex flex-wrap items-center gap-3"
        >
          {render_slot(@actions)}
          <.button
            :if={@item.trailer_url}
            id={"#{@id}-trailer"}
            variant="ghost"
            href={@item.trailer_url}
            target="_blank"
            rel="noopener noreferrer"
          >
            <.icon name="hero-film" class="size-4" /> Trailer
          </.button>
        </div>
      </div>
    </section>
    """
  end

  @doc """
  Who made it, under a movie or show's banner: directed, written and scored by, a movie's
  studio, and the cast in billing order with their headshots. Nothing when none is known.
  """
  attr :item, Item, required: true
  attr :people, :list, required: true, doc: "its Thalia.Metadata.Person list, in order"
  attr :id, :string, default: "credits"

  def credits(assigns) do
    # Indexed before filtering: a headshot's URL names its place in the whole list
    indexed = Enum.with_index(assigns.people)
    names = fn kind -> for {%{kind: ^kind} = p, _i} <- indexed, uniq: true, do: p.name end

    facts =
      Enum.reject(
        [
          {"Directed by", names.(:director)},
          {"Written by", names.(:writer)},
          {"Music by", names.(:composer)},
          # A show's network is in its banner already
          {"Studio",
           if(assigns.item.type == :movie, do: List.wrap(assigns.item.network), else: [])}
        ],
        &(elem(&1, 1) == [])
      )

    assigns =
      assign(assigns,
        facts: facts,
        cast: Enum.filter(indexed, &(elem(&1, 0).kind == :actor))
      )

    ~H"""
    <section
      :if={@facts != [] or @cast != []}
      id={@id}
      class="px-[clamp(16px,4vw,48px)] py-8"
    >
      <dl
        :if={@facts != []}
        id={"#{@id}-facts"}
        class="grid max-w-3xl grid-cols-[auto_1fr] gap-x-8 gap-y-2 text-sm"
      >
        <%= for {label, names} <- @facts do %>
          <dt class="text-muted">{label}</dt>
          <dd>{Enum.join(names, ", ")}</dd>
        <% end %>
      </dl>

      <div :if={@cast != []} class={[@facts != [] && "mt-8"]}>
        <h2 class="font-display text-xl">Cast</h2>
        <ul id={"#{@id}-cast"} class="mt-4 flex gap-5 overflow-x-auto pb-3">
          <li
            :for={{person, index} = entry <- @cast}
            id={"#{@id}-cast-#{index}"}
            class="group w-28 shrink-0"
          >
            <img
              :if={person_image_url(@item, entry, 112)}
              src={person_image_url(@item, entry, 112)}
              srcset={"#{person_image_url(@item, entry, 112)} 1x, #{person_image_url(@item, entry, 224)} 2x"}
              alt=""
              loading="lazy"
              decoding="async"
              class="size-28 rounded-full bg-surface-2 object-cover object-top ring-1 ring-line transition duration-200 group-hover:ring-accent"
            />
            <div
              :if={!person_image_url(@item, entry, 112)}
              class="grid size-28 place-items-center rounded-full bg-gradient-to-br from-surface-2 to-line font-display text-2xl text-muted/70 ring-1 ring-line"
              aria-hidden="true"
            >
              {initials(person.name)}
            </div>
            <p class="mt-2 truncate text-center text-sm font-semibold" title={person.name}>
              {person.name}
            </p>
            <p :if={person.role} class="truncate text-center text-xs text-muted" title={person.role}>
              {person.role}
            </p>
          </li>
        </ul>
      </div>
    </section>
    """
  end

  @doc """
  The home page carousel: what's being watched, then the newest additions.
  The active dot fills over 9 seconds, then the next slide comes; hovering
  pauses it. The `.Hero` hook below does the switching.
  """
  attr :slides, :list, required: true

  def hero_carousel(assigns) do
    ~H"""
    <section
      id="hero"
      phx-hook=".Hero"
      class="group/hero relative -mt-16 h-[70vh] min-h-96 overflow-hidden"
      aria-roledescription="carousel"
      aria-label="Featured"
    >
      <div
        :for={{slide, i} <- Enum.with_index(@slides)}
        data-slide={i}
        class={[
          "absolute inset-0 transition-opacity duration-700",
          if(i == 0, do: "opacity-100", else: "pointer-events-none opacity-0")
        ]}
        aria-hidden={i != 0 && "true"}
      >
        <% top = slide.entry.show || slide.entry.item %>
        <.artwork item={top} kind={:backdrop} width={1920} class="absolute inset-0 size-full" />
        <div class="absolute inset-0 bg-gradient-to-t from-bg via-bg/60 to-transparent" />
        <div class="absolute inset-0 bg-gradient-to-r from-bg/80 to-transparent" />
        <div class="absolute bottom-16 left-0 max-w-2xl px-[clamp(16px,4vw,48px)]">
          <p class="text-xs font-semibold uppercase tracking-widest text-accent">
            {if slide.kind == :continue,
              do: "Continue watching",
              else: "New in #{slide.library_name}"}
          </p>
          <h2 class="mt-2 font-display text-4xl md:text-5xl">{top.title}</h2>
          <p :if={top.overview} class="mt-3 line-clamp-3 text-ink/85">{top.overview}</p>
          <div class="mt-5 flex gap-3">
            <.button
              :if={play_path(slide.entry.item)}
              variant="primary"
              navigate={play_path(slide.entry.item)}
            >
              <.icon name="hero-play-solid" class="size-4" />
              {if slide.kind == :continue, do: "Resume", else: "Play"}
            </.button>
            <.button :if={item_path(top)} variant="ghost" navigate={item_path(top)}>
              More info
            </.button>
          </div>
        </div>
      </div>

      <div :if={length(@slides) > 1} class="absolute right-[clamp(16px,4vw,48px)] bottom-6 flex gap-2">
        <button
          :for={{slide, i} <- Enum.with_index(@slides)}
          type="button"
          data-dot={i}
          class="h-1 w-8 cursor-pointer overflow-hidden bg-white/25"
          aria-label={"Show #{(slide.entry.show || slide.entry.item).title}"}
        >
          <span class="block h-full origin-left scale-x-0 bg-accent" />
        </button>
      </div>
    </section>

    <script :type={Phoenix.LiveView.ColocatedHook} name=".Hero">
      // Shows one slide at a time; each dot's fill is a CSS animation, and when
      // it ends the next slide comes. Hovering or focusing pauses the animation,
      // which pauses the rotation with it.
      export default {
        mounted() {
          this.index = 0
          this.slides = [...this.el.querySelectorAll("[data-slide]")]
          this.dots = [...this.el.querySelectorAll("[data-dot]")]
          this.dots.forEach((dot, i) => {
            dot.addEventListener("click", () => this.go(i))
            dot.firstElementChild.addEventListener("animationend", () => this.go(i + 1))
          })
          const pause = (paused) => this.dots.forEach(d =>
            d.firstElementChild.style.animationPlayState = paused ? "paused" : "running")
          this.el.addEventListener("mouseenter", () => pause(true))
          this.el.addEventListener("mouseleave", () => pause(false))
          this.go(0)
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
    </script>
    """
  end

  ## Menus

  @doc """
  A "⋯" button opening a small menu. Each action is a map with `:label`,
  `:event` and `:value` (the `phx-value-*` params), and optionally `:disabled`.
  """
  attr :id, :string, required: true
  attr :label, :string, default: "More actions"
  attr :actions, :list, required: true
  attr :size, :string, default: "normal", values: ~w(normal large)

  def item_menu(assigns) do
    ~H"""
    <div id={@id} class="relative">
      <button
        type="button"
        aria-label={@label}
        aria-haspopup="menu"
        phx-click={JS.toggle(to: "##{@id}-menu")}
        class={[
          "grid cursor-pointer place-items-center border border-line text-muted transition hover:border-accent hover:text-ink",
          if(@size == "large", do: "size-10", else: "size-8")
        ]}
      >
        <.icon name="hero-ellipsis-horizontal" class="size-5" />
      </button>
      <ul
        id={"#{@id}-menu"}
        role="menu"
        phx-click-away={JS.hide(to: "##{@id}-menu")}
        class="absolute right-0 z-30 mt-1 hidden min-w-56 border border-line bg-surface-2 py-1 shadow-xl shadow-black/50"
      >
        <li :for={action <- @actions} role="none">
          <button
            type="button"
            role="menuitem"
            disabled={action[:disabled]}
            phx-click={
              JS.push(action.event, value: action[:value] || %{}) |> JS.hide(to: "##{@id}-menu")
            }
            class="block w-full cursor-pointer px-4 py-2 text-left text-sm transition hover:bg-line disabled:cursor-default disabled:opacity-40"
          >
            {action.label}
          </button>
        </li>
      </ul>
    </div>
    """
  end

  ## Episodes

  @doc "One episode in a show page's list."
  attr :episode, Item, required: true
  attr :show, Item, required: true
  attr :next?, :boolean, default: false
  attr :id, :string, required: true

  def episode_row(assigns) do
    ep = assigns.episode

    number =
      cond do
        ep.episode_number == nil -> nil
        ep.season_number == 0 -> "Special #{ep.episode_number}"
        true -> "#{ep.episode_number}."
      end

    assigns =
      assign(assigns,
        number: number,
        art: if(:thumb in ep.images, do: {ep, :thumb}, else: {assigns.show, :backdrop}),
        progress: progress(ep),
        width: @episode_width
      )

    ~H"""
    <li
      id={@id}
      class="group relative flex gap-4 px-[clamp(16px,4vw,48px)] py-3 transition hover:bg-surface"
    >
      <.link
        navigate={"/watch/#{@episode.id}"}
        class="relative aspect-video w-40 shrink-0 overflow-hidden bg-surface-2 sm:w-56"
        aria-label={"Play #{episode_label(@episode)} #{@episode.title}"}
      >
        <.artwork item={elem(@art, 0)} kind={elem(@art, 1)} width={@width} class="size-full" />
        <span class="absolute inset-0 grid place-items-center bg-black/40 opacity-0 transition group-hover:opacity-100">
          <.icon name="hero-play-solid" class="size-8" />
        </span>
        <.progress_bar :if={@progress} value={@progress} class="absolute inset-x-0 bottom-0" />
      </.link>
      <div class={["min-w-0 flex-1", @episode.watch && @episode.watch.played && "opacity-60"]}>
        <h3 class="font-semibold">
          <span :if={@number} class="text-muted">{@number}</span>
          {@episode.title}
          <.tag :if={@next?} variant="accent">Up next</.tag>
        </h3>
        <p class="mt-0.5 flex gap-3 text-xs text-muted">
          <span :if={@episode.air_date}>{Calendar.strftime(@episode.air_date, "%-d %b %Y")}</span>
          <span :if={@episode.duration_ms}>{format_duration(@episode.duration_ms)}</span>
          <span :if={@episode.watch && @episode.watch.played}>✓ Watched</span>
        </p>
        <p :if={@episode.overview} class="mt-2 line-clamp-2 text-sm text-ink/80">
          {@episode.overview}
        </p>
      </div>
      <.item_menu
        id={"#{@id}-menu"}
        label={"More actions for #{@episode.title}"}
        actions={[
          if(@episode.watch && @episode.watch.played,
            do: %{
              label: "Mark as unwatched",
              event: "set_watched",
              value: %{id: @episode.id, watched: false}
            },
            else: %{
              label: "Mark as watched",
              event: "set_watched",
              value: %{id: @episode.id, watched: true}
            }
          )
        ]}
      />
    </li>
    """
  end
end
