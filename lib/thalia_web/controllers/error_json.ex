defmodule ThaliaWeb.ErrorJSON do
  @moduledoc """
  Renders JSON errors in calliope's `Error` shape, which existing clients
  expect: `{"status": 404, "title": "Not Found", "details": {}}`.

  The endpoint uses this for crashes and unknown routes (see config/config.exs);
  `ThaliaWeb.API.FallbackController` uses `error/1` for the API's own errors.
  """

  @doc "An `Error` body. `details` holds per-field messages, if any."
  def error(%{status: status, title: title} = assigns) do
    %{status: status, title: title, details: Map.get(assigns, :details, %{})}
  end

  # "404.json" -> status 404, title "Not Found".
  def render(template, _assigns) do
    status = template |> String.split(".") |> hd() |> String.to_integer()
    error(%{status: status, title: Phoenix.Controller.status_message_from_template(template)})
  end
end
