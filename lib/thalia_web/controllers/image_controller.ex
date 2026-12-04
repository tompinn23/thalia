defmodule ThaliaWeb.ImageController do
  @moduledoc """
  `GET /media/items/:id/images/:kind?width=`: an item's artwork for the web UI's `<img>`
  tags (see `ThaliaWeb.MediaHelpers.image_url/3`): an image file beside the media or
  provider artwork (see `Thalia.Metadata.Images`), scaled down to `width` (1..4096) by
  `Thalia.ImageResizer`, or sent as it is without one. `GET /media/items/:id/people/:index/image?width=`
  likewise sends the headshot of someone in its cast or crew (see
  `ThaliaWeb.MediaHelpers.person_image_url/3`).

  The ETag is the image's version (see `Thalia.Metadata.Images.version/1`) and the width,
  and the browser may keep it for a day.
  """
  use ThaliaWeb, :controller

  require Logger

  alias Thalia.ImageResizer
  alias Thalia.Metadata.Images

  @kinds ~w(backdrop banner logo poster thumb)

  def show(conn, %{"id" => id, "kind" => kind} = params) do
    with {:ok, width} <- width(params["width"]),
         {item_id, ""} <- Integer.parse(id),
         %Plug.Conn{} = conn <- artwork(conn, item_id, kind, {width, nil}) do
      conn
    else
      {:error, :bad_width} ->
        send_resp(conn, 400, "width must be a whole number from 1 to #{ImageResizer.max_width()}")

      {:error, {:failed, _reason}} ->
        send_resp(conn, 502, "The #{kind} image of item #{id} could not be sent")

      _not_found ->
        send_resp(conn, 404, "No #{kind} image for item #{id}")
    end
  end

  def person(conn, %{"id" => id, "index" => index} = params) do
    with {:ok, width} <- width(params["width"]),
         {item_id, ""} <- Integer.parse(id),
         {index, ""} when index >= 0 <- Integer.parse(index),
         %Plug.Conn{} = conn <- person_image(conn, item_id, index, {width, nil}) do
      conn
    else
      {:error, :bad_width} ->
        send_resp(conn, 400, "width must be a whole number from 1 to #{ImageResizer.max_width()}")

      {:error, {:failed, _reason}} ->
        send_resp(conn, 502, "The image of person #{index} of item #{id} could not be sent")

      _not_found ->
        send_resp(conn, 404, "No image of person #{index} of item #{id}")
    end
  end

  @doc """
  Sends the `kind` artwork of item `item_id`, scaled down to fit `{max_width, max_height}`
  (`{nil, nil}`: as stored), or 304 when the request's `If-None-Match` names this version. For
  this route and the API's (`ThaliaWeb.API.ImageController`); each bound is already checked
  (1..#{ImageResizer.max_width()}).
  """
  @spec artwork(
          Plug.Conn.t(),
          integer(),
          String.t(),
          {pos_integer() | nil, pos_integer() | nil}
        ) :: Plug.Conn.t() | {:error, :not_found | {:failed, String.t()}}
  def artwork(conn, item_id, kind, box) when kind in @kinds do
    with {:ok, source} <- Images.source(item_id, kind) do
      send_source(conn, source, "The #{kind} image of item #{item_id}", box)
    end
  end

  def artwork(_conn, _item_id, _kind, _box), do: {:error, :not_found}

  @doc """
  Like `artwork/4`, for the headshot of the person at `index` (from 0) in an item's cast
  and crew. For this controller's `person/2` and the API's `ThaliaWeb.API.ImageController`.
  """
  @spec person_image(
          Plug.Conn.t(),
          integer(),
          non_neg_integer(),
          {pos_integer() | nil, pos_integer() | nil}
        ) :: Plug.Conn.t() | {:error, :not_found | {:failed, String.t()}}
  def person_image(conn, item_id, index, box) do
    with {:ok, source} <- Images.person_source(item_id, index) do
      send_source(conn, source, "The image of person #{index} of item #{item_id}", box)
    end
  end

  # `what` names the image in errors, e.g. "The poster image of item 42"
  defp send_source(conn, source, what, {width, height} = box) do
    with {:ok, version} <- Images.version(source) do
      etag = ~s("#{version}#{width && "-#{width}"}#{height && "-h#{height}"}")

      conn =
        conn
        |> put_resp_header("etag", etag)
        |> put_resp_header("cache-control", "private, max-age=86400")

      if etag in get_req_header(conn, "if-none-match"),
        do: send_resp(conn, 304, ""),
        else: send_image(conn, what, source, box)
    end
  end

  @doc "A `width`/`maxWidth`/`maxHeight` parameter: nil for none, else 1..#{ImageResizer.max_width()}."
  @spec width(String.t() | nil) :: {:ok, pos_integer() | nil} | {:error, :bad_width}
  def width(nil), do: {:ok, nil}

  def width(text) do
    case Integer.parse(text) do
      {width, ""} ->
        if width in 1..ImageResizer.max_width()//1, do: {:ok, width}, else: {:error, :bad_width}

      _ ->
        {:error, :bad_width}
    end
  end

  defp send_image(conn, what, source, box) do
    with {:ok, original} <- Images.file(source),
         {:ok, path} <-
           if(box == {nil, nil}, do: {:ok, original}, else: ImageResizer.resize(original, box)) do
      conn
      |> put_resp_content_type(MIME.from_path(path), nil)
      |> send_file(200, path)
    else
      {:error, reason} ->
        Logger.warning("#{what} could not be sent: #{reason}")
        {:error, {:failed, "#{what} could not be sent: #{reason}"}}
    end
  end
end
