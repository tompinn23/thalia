defmodule ThaliaWeb.BookLive do
  @moduledoc """
  An audiobook: its cover, who wrote and reads it, its series, how far through it the listener
  is, and its chapters, each of which starts the player there (`/listen/:id?at=<ms>`).
  """
  use ThaliaWeb, :live_view

  on_mount ThaliaWeb.ItemActions

  alias Thalia.Media
  alias ThaliaWeb.ItemActions

  @cover_width 480

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.notice :if={!@book} id="no-book" title="No such audiobook" />

      <%= if @book do %>
        <section id="book-hero" class="relative -mt-16 overflow-hidden">
          <div :if={:poster in @book.item.images} class="absolute inset-0" aria-hidden="true">
            <.artwork
              item={@book.item}
              kind={:poster}
              width={160}
              class="size-full scale-125 opacity-40 blur-3xl saturate-150"
            />
          </div>
          <div class="absolute inset-0 bg-gradient-to-t from-bg via-bg/80 to-bg/30" />

          <div class="relative flex flex-col gap-8 px-[clamp(16px,4vw,48px)] pt-28 pb-10 md:flex-row md:items-end">
            <div class="w-56 shrink-0 self-center md:w-64 md:self-auto">
              <.artwork
                item={@book.item}
                kind={:poster}
                width={@cover_width}
                class="aspect-square w-full shadow-2xl shadow-black/60 ring-1 ring-white/10"
              />
            </div>

            <div class="min-w-0 max-w-2xl">
              <p
                :if={series_label(@book.item)}
                id="book-series"
                class="text-xs font-semibold tracking-widest text-accent uppercase"
              >
                {series_label(@book.item)}
              </p>
              <h1 class="mt-2 font-display text-4xl leading-tight md:text-5xl">
                {@book.item.title}
              </h1>
              <p class="mt-3 text-lg text-ink/90">
                <span :if={@book.item.author} id="book-author">by {@book.item.author}</span>
              </p>
              <p :if={@book.item.narrator} id="book-narrator" class="text-sm text-muted">
                Read by {@book.item.narrator}
              </p>

              <p class="mt-4 flex flex-wrap items-center gap-x-3 gap-y-1 text-sm text-muted">
                <span :if={@book.item.year}>{@book.item.year}</span>
                <span :if={@book.item.duration_ms}>{format_duration(@book.item.duration_ms)}</span>
                <span>{pluralize(length(@book.chapters), "chapter")}</span>
                <span :if={@book.item.network}>{@book.item.network}</span>
                <span :if={@book.item.watch && @book.item.watch.played}>✓ Finished</span>
              </p>

              <ul :if={@book.item.genres != []} class="mt-3 flex flex-wrap gap-2">
                <li :for={genre <- Enum.take(@book.item.genres, 5)}>
                  <.tag>{genre}</.tag>
                </li>
              </ul>

              <div :if={progress(@book.item)} id="book-progress" class="mt-5 max-w-sm">
                <.progress_bar value={progress(@book.item)} label="Progress through the book" />
                <p class="mt-1.5 text-xs text-muted">
                  {round(progress(@book.item) * 100)}% · {time_left(@book.item)}
                  <span :if={@current}>· in {@current.title}</span>
                </p>
              </div>

              <div class="mt-6 flex flex-wrap items-center gap-3">
                <.button
                  :if={@book.parts != []}
                  id="book-listen"
                  variant="primary"
                  navigate={~p"/listen/#{@book.item.id}"}
                >
                  <.icon name="hero-play-solid" class="size-4" />{listen_label(@book.item)}
                </.button>
                <.item_menu
                  id="book-menu"
                  size="large"
                  label={"More actions for #{@book.item.title}"}
                  actions={ItemActions.menu(assigns, @book.item)}
                />
              </div>
            </div>
          </div>
        </section>

        <p
          :if={@book.item.overview}
          id="book-overview"
          class="max-w-3xl px-[clamp(16px,4vw,48px)] pb-2 leading-relaxed whitespace-pre-line text-ink/90"
        >
          {@book.item.overview}
        </p>

        <section class="px-[clamp(16px,4vw,48px)] py-8">
          <h2 class="font-display text-xl">Chapters</h2>
          <ol id="chapters" class="mt-4 max-w-3xl divide-y divide-line border-y border-line">
            <li :for={chapter <- @book.chapters} id={"chapter-#{chapter.index}"}>
              <.link
                navigate={~p"/listen/#{@book.item.id}?at=#{chapter.start_ms}"}
                class={[
                  "group flex items-center gap-4 px-2 py-3 transition hover:bg-surface",
                  chapter_state(chapter, @position) == :done && "text-muted"
                ]}
              >
                <span class="grid w-8 shrink-0 place-items-center text-sm text-muted tabular-nums">
                  <span class="group-hover:hidden">{chapter.index + 1}</span>
                  <.icon name="hero-play-solid" class="hidden size-4 text-accent group-hover:block" />
                </span>
                <span class="min-w-0 flex-1 truncate">
                  {chapter.title}
                  <.tag :if={@current && @current.index == chapter.index} variant="accent">
                    Up next
                  </.tag>
                </span>
                <span class="shrink-0 text-xs text-muted tabular-nums">
                  {format_clock(chapter.end_ms - chapter.start_ms)}
                </span>
              </.link>
            </li>
          </ol>

          <p id="book-files" class="mt-4 text-xs text-muted">
            {pluralize(length(@book.parts), "file")} · {formats(@book.parts)}
          </p>
        </section>
      <% end %>
    </Layouts.app>
    """
  end

  @impl true
  def mount(%{"id" => id}, _session, socket) do
    {:ok, socket |> assign(:id, parse_id(id)) |> load()}
  end

  @impl true
  def handle_info(:reload, socket), do: {:noreply, load(socket)}

  defp load(socket) do
    book = socket.assigns.id && Media.get_book(socket.assigns.current_scope, socket.assigns.id)
    position = (book && book.item.watch && book.item.watch.position_ms) || 0

    current =
      book && position > 0 &&
        Enum.find(book.chapters, &(&1.start_ms <= position and position < &1.end_ms))

    socket
    |> assign(:book, book)
    |> assign(:position, position)
    |> assign(:current, current || nil)
    |> assign(:cover_width, @cover_width)
    |> assign(:page_title, if(book, do: book.item.title, else: "No such audiobook"))
  end

  defp chapter_state(chapter, position) when position > 0 and chapter.end_ms <= position,
    do: :done

  defp chapter_state(_chapter, _position), do: :ahead

  defp listen_label(item) do
    cond do
      progress(item) -> "Resume"
      item.watch && item.watch.played -> "Listen again"
      true -> "Listen"
    end
  end

  # "MP3", "M4B · MP3": the parts' kinds, by extension.
  defp formats(parts) do
    parts
    |> Enum.map(&(&1.file.path |> Path.extname() |> String.trim_leading(".") |> String.upcase()))
    |> Enum.uniq()
    |> Enum.join(" · ")
  end
end
