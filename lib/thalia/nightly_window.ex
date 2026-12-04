defmodule Thalia.NightlyWindow do
  @moduledoc """
  The hours background maintenance runs in: intro and credits detection
  (`Thalia.Segments.Queue`) and automatic trickplay (`Thalia.Trickplay.Queue`).
  `config :thalia, :nightly_window, {from, to}` takes two `Time`s of the server's local time,
  which may span midnight.
  """

  @doc "When the window open now opened, or nil outside it."
  @spec opened_at() :: NaiveDateTime.t() | nil
  def opened_at, do: opened_at(NaiveDateTime.local_now(), window())

  @doc "When the window `{from, to}` that `now` is in opened, or nil outside it."
  @spec opened_at(NaiveDateTime.t(), {Time.t(), Time.t()}) :: NaiveDateTime.t() | nil
  def opened_at(now, {from, to}) do
    date = NaiveDateTime.to_date(now)
    time = NaiveDateTime.to_time(now)
    after_from = Time.compare(time, from) != :lt
    before_to = Time.compare(time, to) == :lt

    cond do
      Time.compare(from, to) == :lt ->
        if after_from and before_to, do: NaiveDateTime.new!(date, from)

      after_from ->
        NaiveDateTime.new!(date, from)

      before_to ->
        NaiveDateTime.new!(Date.add(date, -1), from)

      true ->
        nil
    end
  end

  defp window do
    case Application.fetch_env!(:thalia, :nightly_window) do
      {%Time{} = from, %Time{} = to} when from != to ->
        {from, to}

      other ->
        raise ArgumentError,
              "config :thalia, :nightly_window must be {from, to}, two different Times; got #{inspect(other)}"
    end
  end
end
