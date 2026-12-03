defmodule ThaliaWeb.AdminLive.Health do
  @moduledoc """
  Library health: per library, how many titles need attention in each
  category. Clicking a count lists the problems, 50 at a time.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Health

  @page 50

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title="Admin" />
      <.admin_section id="health" title="Library health">
        <.empty :if={@summaries == []} id="no-health">No libraries.</.empty>

        <.admin_card :for={summary <- @summaries} id={"health-#{summary.library_id}"}>
          <header class="flex flex-wrap items-baseline justify-between gap-2">
            <h3 class="text-lg font-semibold">{summary.name}</h3>
            <.meta>{total_label(summary)}</.meta>
          </header>
          <div class="mt-4 grid grid-cols-2 gap-2 sm:grid-cols-3">
            <button
              :for={category <- @categories}
              type="button"
              phx-click="open"
              phx-value-library={summary.library_id}
              phx-value-category={category.id}
              disabled={count(summary, category.id) == 0}
              title={category.hint}
              class={[
                "cursor-pointer border p-3 text-left transition disabled:cursor-default disabled:opacity-40",
                if(open?(@open, summary.library_id, category.id),
                  do: "border-accent bg-surface-2",
                  else: "border-line hover:border-accent"
                )
              ]}
            >
              <span class="block font-display text-2xl">{count(summary, category.id)}</span>
              <span class="text-xs text-muted">{category.label}</span>
            </button>
          </div>

          <div :if={open?(@open, summary.library_id)} class="mt-4">
            <ul class="divide-y divide-line border border-line">
              <li
                :for={problem <- @open.items}
                class="flex flex-wrap justify-between gap-2 px-3 py-2 text-sm"
              >
                <div class="min-w-0">
                  <.link
                    :if={problem_path(problem)}
                    navigate={problem_path(problem)}
                    class="font-semibold hover:text-accent"
                  >
                    {problem.title}
                  </.link>
                  <span :if={!problem_path(problem)} class="font-semibold">{problem.title}</span>
                  <p
                    :if={problem.path || problem.subtitle}
                    class="truncate font-mono text-xs text-muted"
                  >
                    {if problem.path, do: display_path(problem.path), else: problem.subtitle}
                  </p>
                </div>
                <span :if={problem.detail} class="text-xs text-muted">{problem.detail}</span>
              </li>
            </ul>
            <.button
              :if={length(@open.items) < @open.total}
              variant="ghost"
              class="mt-2"
              phx-click="more"
            >
              Show more ({@open.total - length(@open.items)} left)
            </.button>
          </div>
        </.admin_card>
      </.admin_section>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    {:ok,
     socket
     |> assign(page_title: "Health", categories: Health.categories(), open: nil)
     |> assign(:summaries, Health.summaries(socket.assigns.current_scope))}
  end

  @impl true
  def handle_event("open", %{"library" => library, "category" => category}, socket) do
    library_id = String.to_integer(library)
    category = Enum.find(Health.categories(), &(to_string(&1.id) == category)).id

    if open?(socket.assigns.open, library_id, category) do
      {:noreply, assign(socket, :open, nil)}
    else
      page =
        Health.list_problems(socket.assigns.current_scope, library_id, category,
          offset: 0,
          limit: @page
        )

      open = %{library_id: library_id, category: category, items: page.items, total: page.total}
      {:noreply, assign(socket, :open, open)}
    end
  end

  def handle_event("more", _params, socket) do
    %{library_id: id, category: category, items: items} = open = socket.assigns.open

    page =
      Health.list_problems(socket.assigns.current_scope, id, category,
        offset: length(items),
        limit: @page
      )

    {:noreply, assign(socket, :open, %{open | items: items ++ page.items, total: page.total})}
  end

  defp count(summary, category), do: Map.get(summary.counts, category, 0)

  defp total_label(summary) do
    case summary.counts |> Map.values() |> Enum.sum() do
      0 -> "Nothing needs attention"
      n -> "#{n} to look at"
    end
  end

  defp open?(nil, _library_id), do: false
  defp open?(open, library_id), do: open.library_id == library_id

  defp open?(open, library_id, category),
    do: open?(open, library_id) and open.category == category

  defp problem_path(%{item_id: nil}), do: nil
  defp problem_path(%{item_type: :movie, item_id: id}), do: "/movies/#{id}"
  defp problem_path(%{item_type: :show, item_id: id}), do: "/shows/#{id}"
  defp problem_path(%{item_id: id}), do: "/watch/#{id}"
end
