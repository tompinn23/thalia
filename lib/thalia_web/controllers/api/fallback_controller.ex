defmodule ThaliaWeb.API.FallbackController do
  @moduledoc """
  Turns what API controller actions return on failure into calliope's
  `Error` responses. Controllers say `action_fallback ThaliaWeb.API.FallbackController`
  and can then end in a `with` whose `else` they leave out.
  """
  use Phoenix.Controller, formats: [:json]

  import Plug.Conn

  alias ThaliaWeb.ErrorJSON

  def call(conn, {:error, :not_found}), do: error(conn, :not_found, "Not found")

  def call(conn, {:error, :not_implemented}),
    do: error(conn, :not_implemented, "Not implemented yet")

  def call(conn, {:error, %Ecto.Changeset{} = changeset}) do
    error(conn, :bad_request, "Invalid request", details(changeset))
  end

  # nil from a "get" context function: treat as not found.
  def call(conn, nil), do: call(conn, {:error, :not_found})

  defp error(conn, status, title, details \\ %{}) do
    conn
    |> put_status(status)
    |> put_view(json: ErrorJSON)
    |> render(:error, status: Plug.Conn.Status.code(status), title: title, details: details)
  end

  # %{limit: ["must be less than or equal to 500"]}, as the spec's examples show.
  defp details(changeset) do
    Ecto.Changeset.traverse_errors(changeset, fn {message, opts} ->
      Regex.replace(~r"%{(\w+)}", message, fn _, key ->
        opts |> Keyword.get(String.to_existing_atom(key), key) |> to_string()
      end)
    end)
  end
end
