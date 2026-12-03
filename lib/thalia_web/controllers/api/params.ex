defmodule ThaliaWeb.API.Params do
  @moduledoc """
  Request parameters the API's controllers share, checked against the spec: path ids and
  `limit`/`offset` paging. Failures are what `ThaliaWeb.API.FallbackController` turns into
  404 and 400.
  """

  import Ecto.Changeset

  @doc "A path id: `{:error, :not_found}` for anything but a positive integer."
  @spec id(String.t() | nil) :: {:ok, pos_integer()} | {:error, :not_found}
  def id(param) do
    case ThaliaWeb.MediaHelpers.parse_id(param) do
      nil -> {:error, :not_found}
      id -> {:ok, id}
    end
  end

  @doc "`limit` (1..500, default 100) and `offset` (0.., default 0), as context options."
  @spec page(map()) :: {:ok, keyword()} | {:error, Ecto.Changeset.t()}
  def page(params) do
    {%{limit: 100, offset: 0}, %{limit: :integer, offset: :integer}}
    |> cast(params, [:limit, :offset])
    |> validate_number(:limit, greater_than_or_equal_to: 1, less_than_or_equal_to: 500)
    |> validate_number(:offset, greater_than_or_equal_to: 0)
    |> apply_action(:validate)
    |> case do
      {:ok, page} -> {:ok, [limit: page.limit, offset: page.offset]}
      error -> error
    end
  end
end
