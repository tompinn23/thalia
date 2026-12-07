defmodule ThaliaWeb.ListenLive do
  @moduledoc """
  The audiobook player (`/listen/:id`, `?at=<ms>` to start at a point in the book).

  The page is rendered here; the `AudiobookPlayer` hook (assets/js/hooks/audiobook.js) plays
  it, in a `phx-update="ignore"` container, from the book in its `data-book`: the parts in
  order with where each starts, and the chapters on the book's timeline. It plays each part as
  a plain file when the browser can, else streams it (`POST /api/v1/items/:id/playback` with
  the part's `fileId`), moves on to the next part when one ends, and reports the position in
  the whole book to `/api/v1/items/:id/progress`. Chapter skips, 15/30 s skips, playback speed,
  a sleep timer, keyboard and the system's media controls are all in the hook.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Media

  @cover_width 640
  @rates [0.75, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0]
  @sleep_minutes [5, 10, 15, 30, 45, 60]

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.notice :if={!@book} id="nothing-to-play" title="No such audiobook" />

      <div
        :if={@book}
        id="listen"
        phx-hook="AudiobookPlayer"
        phx-update="ignore"
        data-book={@data}
        class="relative -mt-16 min-h-[calc(100dvh-0px)] overflow-hidden"
      >
        <div :if={:poster in @book.item.images} class="absolute inset-0" aria-hidden="true">
          <.artwork
            item={@book.item}
            kind={:poster}
            width={160}
            class="size-full scale-125 opacity-50 blur-3xl saturate-150"
          />
        </div>
        <div class="absolute inset-0 bg-gradient-to-b from-bg/40 via-bg/80 to-bg" />

        <audio id="listen-audio" preload="metadata" class="hidden"></audio>

        <div class="relative mx-auto flex max-w-5xl flex-col gap-10 px-[clamp(16px,4vw,48px)] pt-24 pb-16 lg:flex-row lg:items-start">
          <div class="mx-auto w-full max-w-md shrink-0 lg:mx-0 lg:w-[26rem]">
            <.link
              navigate={~p"/books/#{@book.item.id}"}
              class="mb-5 inline-flex items-center gap-1 text-sm text-muted transition hover:text-ink"
            >
              <.icon name="hero-chevron-left" class="size-4" /> {@book.item.title}
            </.link>

            <div class="relative">
              <.artwork
                item={@book.item}
                kind={:poster}
                width={@cover_width}
                class="aspect-square w-full shadow-2xl shadow-black/70 ring-1 ring-white/10"
              />
              <div
                id="listen-status"
                class="absolute inset-0 hidden place-items-center bg-black/60 p-6 text-center text-sm backdrop-blur-sm"
                role="status"
              >
              </div>
            </div>

            <div class="mt-6 text-center">
              <p
                id="listen-chapter"
                class="truncate text-xs font-semibold tracking-widest text-accent uppercase"
              >
                &nbsp;
              </p>
              <h1 class="mt-1.5 truncate font-display text-2xl" title={@book.item.title}>
                {@book.item.title}
              </h1>
              <p :if={@book.item.author} class="mt-1 truncate text-sm text-muted">
                {@book.item.author}{if @book.item.narrator,
                  do: " · read by #{@book.item.narrator}"}
              </p>
            </div>

            <div class="mt-6">
              <input
                id="listen-seek"
                type="range"
                min="0"
                max="1000"
                step="1"
                value="0"
                aria-label="Position in the chapter"
                class="listen-seek w-full cursor-pointer"
              />
              <div class="mt-1 flex justify-between text-xs text-muted tabular-nums">
                <span id="listen-elapsed">0:00</span>
                <span id="listen-book-left" class="text-ink/70"></span>
                <span id="listen-remaining">-0:00</span>
              </div>
            </div>

            <div class="mt-5 flex items-center justify-between">
              <.control id="listen-prev" label="Previous chapter" icon="hero-backward-solid" />
              <.control
                id="listen-back"
                label="Back 15 seconds"
                text="15"
                icon="hero-arrow-uturn-left"
              />
              <button
                id="listen-toggle"
                type="button"
                aria-label="Play"
                class="grid size-16 cursor-pointer place-items-center rounded-full bg-accent text-accent-ink shadow-lg shadow-accent/20 transition hover:scale-105 active:scale-95 disabled:cursor-wait disabled:opacity-70"
              >
                <span data-icon="play"><.icon name="hero-play-solid" class="size-7 translate-x-0.5" /></span>
                <span data-icon="pause" class="hidden"><.icon name="hero-pause-solid" class="size-7" /></span>
              </button>
              <.control
                id="listen-forward"
                label="Forward 30 seconds"
                text="30"
                icon="hero-arrow-uturn-right"
              />
              <.control id="listen-next" label="Next chapter" icon="hero-forward-solid" />
            </div>

            <div class="mt-6 flex items-center justify-center gap-3 text-sm">
              <div class="relative">
                <button
                  id="listen-speed"
                  type="button"
                  aria-haspopup="menu"
                  class="min-w-16 cursor-pointer border border-line bg-surface/60 px-3 py-1.5 font-semibold tabular-nums transition hover:border-accent"
                >
                  1×
                </button>
                <ul
                  id="listen-speed-menu"
                  role="menu"
                  class="absolute bottom-full left-1/2 z-20 mb-2 hidden -translate-x-1/2 border border-line bg-surface-2 py-1 shadow-xl shadow-black/50"
                >
                  <li :for={rate <- @rates} role="none">
                    <button
                      type="button"
                      role="menuitemradio"
                      data-rate={rate}
                      class="block w-full cursor-pointer px-5 py-1.5 text-center tabular-nums transition hover:bg-line aria-checked:text-accent"
                    >
                      {format_rate(rate)}
                    </button>
                  </li>
                </ul>
              </div>

              <div class="relative">
                <button
                  id="listen-sleep"
                  type="button"
                  aria-haspopup="menu"
                  class="inline-flex min-w-16 cursor-pointer items-center gap-1.5 border border-line bg-surface/60 px-3 py-1.5 tabular-nums transition hover:border-accent"
                >
                  <.icon name="hero-moon" class="size-4" />
                  <span id="listen-sleep-label">Sleep</span>
                </button>
                <ul
                  id="listen-sleep-menu"
                  role="menu"
                  class="absolute bottom-full left-1/2 z-20 mb-2 hidden min-w-44 -translate-x-1/2 border border-line bg-surface-2 py-1 shadow-xl shadow-black/50"
                >
                  <li :for={minutes <- @sleep_minutes} role="none">
                    <button
                      type="button"
                      role="menuitem"
                      data-sleep={minutes}
                      class="block w-full cursor-pointer px-4 py-1.5 text-left transition hover:bg-line"
                    >
                      In {minutes} minutes
                    </button>
                  </li>
                  <li role="none">
                    <button
                      type="button"
                      role="menuitem"
                      data-sleep="chapter"
                      class="block w-full cursor-pointer px-4 py-1.5 text-left transition hover:bg-line"
                    >
                      At the end of the chapter
                    </button>
                  </li>
                  <li role="none">
                    <button
                      type="button"
                      role="menuitem"
                      data-sleep="off"
                      class="block w-full cursor-pointer px-4 py-1.5 text-left text-muted transition hover:bg-line"
                    >
                      Off
                    </button>
                  </li>
                </ul>
              </div>
            </div>
          </div>

          <section class="min-w-0 flex-1" aria-labelledby="listen-chapters-title">
            <h2 id="listen-chapters-title" class="font-display text-lg">Chapters</h2>
            <ol
              id="listen-chapters"
              class="scroller mt-3 max-h-[70vh] divide-y divide-line overflow-y-auto border-y border-line"
            >
              <li :for={chapter <- @book.chapters}>
                <button
                  type="button"
                  data-chapter={chapter.index}
                  class="group flex w-full cursor-pointer items-center gap-4 px-2 py-2.5 text-left transition hover:bg-surface/70 data-[state=done]:text-muted data-[state=current]:bg-accent/10 data-[state=current]:text-ink"
                >
                  <span class="w-7 shrink-0 text-right text-xs text-muted tabular-nums group-data-[state=current]:text-accent">
                    {chapter.index + 1}
                  </span>
                  <span class="min-w-0 flex-1 truncate text-sm group-data-[state=current]:font-semibold">
                    {chapter.title}
                  </span>
                  <span class="shrink-0 text-xs text-muted tabular-nums">
                    {format_clock(chapter.end_ms - chapter.start_ms)}
                  </span>
                </button>
              </li>
            </ol>
          </section>
        </div>
      </div>
    </Layouts.app>
    """
  end

  attr :id, :string, required: true
  attr :label, :string, required: true
  attr :icon, :string, required: true
  attr :text, :string, default: nil

  defp control(assigns) do
    ~H"""
    <button
      id={@id}
      type="button"
      aria-label={@label}
      title={@label}
      class="relative grid size-12 cursor-pointer place-items-center rounded-full text-ink/85 transition hover:bg-white/10 hover:text-ink active:scale-90"
    >
      <.icon name={@icon} class={if(@text, do: "size-7", else: "size-6")} />
      <span
        :if={@text}
        class="absolute inset-x-0 bottom-1.5 text-center text-[0.6rem] font-bold tabular-nums"
      >
        {@text}
      </span>
    </button>
    """
  end

  @impl true
  def mount(%{"id" => id} = params, _session, socket) do
    book = (id = parse_id(id)) && Media.get_book(socket.assigns.current_scope, id)
    book = if book && book.parts != [], do: book

    {:ok,
     socket
     |> assign(
       book: book,
       rates: @rates,
       sleep_minutes: @sleep_minutes,
       cover_width: @cover_width
     )
     |> assign(:data, book && data(book, start_ms(book, params["at"])))
     |> assign(:page_title, if(book, do: book.item.title, else: "No such audiobook"))}
  end

  # Where to start: `?at=`, else where the listener stopped.
  defp start_ms(book, at) do
    duration = book.item.duration_ms || 0

    case at && Integer.parse(at) do
      {ms, ""} when ms >= 0 -> min(ms, duration)
      _ -> (book.item.watch && book.item.watch.position_ms) || 0
    end
  end

  defp data(book, start_ms) do
    item = book.item

    Jason.encode!(%{
      itemId: item.id,
      title: item.title,
      author: item.author,
      cover: image_url(item, :poster, 512),
      durationMs: item.duration_ms || 0,
      startMs: start_ms,
      parts:
        Enum.map(book.parts, fn part ->
          %{
            fileId: part.file.id,
            startMs: part.start_ms,
            durationMs: part.duration_ms,
            mimeType: Thalia.Audiobooks.mime_type(part.file)
          }
        end),
      chapters:
        Enum.map(book.chapters, fn chapter ->
          %{title: chapter.title, startMs: chapter.start_ms, endMs: chapter.end_ms}
        end)
    })
  end

  defp format_rate(rate) do
    text =
      if rate == trunc(rate), do: "#{trunc(rate)}", else: :erlang.float_to_binary(rate, [:short])

    text <> "×"
  end
end
