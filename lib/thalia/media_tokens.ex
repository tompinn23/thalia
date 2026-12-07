defmodule Thalia.MediaTokens do
  @moduledoc """
  Tokens for media URLs: the `?t=` that players which can't send an `Authorization` header
  (HLS players, `<video>`, `<img>`, TVs, cast receivers, mpv) carry instead.

      v1.<kid>.<grant>.<iat>.<uid>.<mac>

  `grant` is one letter, `iat` the issue time in epoch seconds, `uid` the user, and `mac` the
  first 128 bits of HMAC-SHA256 over `v1|grant|resource|iat|uid`, base64url. The resource
  (which session or file) isn't in the token: it comes from the path, so a token works only on
  the URLs it was issued for. It expires 24 hours after `iat`; an artwork token, issued as of
  the start of the day (UTC) so image URLs stay the same all day and cache, after 48.

  A token here only fetches media, never calls the API, and an HMAC is cheap enough to check on
  every segment. It's no JWT on purpose: one goes on every line of a playlist, so it's short,
  and it never leaves the server that made it, so a symmetric key will do. The key is derived
  from the endpoint's `secret_key_base`, as Phoenix derives its own; `kid` names it, so a
  changed secret refuses old tokens as signed with an unknown key.

  Same format as calliope's, so its apps take them as they are.
  """

  alias Thalia.Accounts.User
  alias Thalia.Repo

  @typedoc """
  What a token opens: everything of one HLS session, one file's bytes (direct play), one file's
  subtitles and fonts, one file's trickplay thumbnails, one file's chapter pictures, one
  download's file (so an app's background download needs no header, and outlives its access
  token), or every item's artwork.
  """
  @type grant ::
          {:session, String.t()}
          | {:download, String.t()}
          | {:file, integer()}
          | {:subtitles, integer()}
          | {:trickplay, integer()}
          | {:chapters, integer()}
          | {:images, String.t()}

  @lifetime_s 24 * 3600
  @images_lifetime_s 48 * 3600
  @clock_skew_s 60
  @mac_bytes 16
  @shape ~r/\Av1\.[A-Za-z0-9_-]{1,64}\.[sftkcid]\.\d{1,12}\.\d{1,18}\.[A-Za-z0-9_-]{22}\z/

  @doc "The grant every item's artwork takes."
  @spec images() :: grant()
  def images, do: {:images, "*"}

  @doc "A token for `grant`, issued now to user `user_id`."
  @spec issue(grant(), integer()) :: String.t()
  def issue(grant, user_id), do: issue(grant, user_id, System.os_time(:second))

  @doc """
  User `user_id`'s token for every item's artwork, and when it expires: the same all day, so
  image URLs made with it stay the same and cache.
  """
  @spec issue_images(integer()) :: {String.t(), DateTime.t()}
  def issue_images(user_id) do
    day = Date.utc_today() |> DateTime.new!(~T[00:00:00]) |> DateTime.to_unix()
    {issue(images(), user_id, day), DateTime.from_unix!(day + @images_lifetime_s)}
  end

  defp issue(grant, user_id, iat) do
    {kid, key} = key()
    "v1.#{kid}.#{code(grant)}.#{iat}.#{user_id}." <> mac(key, grant, iat, user_id)
  end

  @doc "The scope a token for `grant` gives: artwork is browsing, the rest playback."
  @spec scope(grant()) :: String.t()
  def scope({:images, _all}), do: "library:read"
  def scope(_grant), do: "playback"

  @doc """
  The user a token was issued to, when it's valid for `grant` (what the request's path needs,
  `grant_for_path/1`); else why not.
  """
  @spec verify(String.t(), grant()) :: {:ok, integer()} | {:error, String.t()}
  def verify(token, grant) do
    {kid, key} = key()

    with true <- Regex.match?(@shape, token) || {:error, "malformed media token"},
         ["v1", token_kid, code, iat, user_id, mac] = String.split(token, "."),
         true <- code == code(grant) || {:error, "media token is not for this URL"},
         true <- token_kid == kid || {:error, "media token signed with an unknown key"},
         iat = String.to_integer(iat),
         user_id = String.to_integer(user_id),
         # Compared as text, so a token has one spelling; in constant time, so how much of a
         # guess matched doesn't show in how long a refusal takes.
         true <-
           Plug.Crypto.secure_compare(mac, mac(key, grant, iat, user_id)) ||
             {:error, "media token is not for this URL"},
         now = System.os_time(:second),
         true <- iat <= now + @clock_skew_s || {:error, "media token issued in the future"},
         true <-
           now <= iat + lifetime(grant) + @clock_skew_s || {:error, "media token expired"} do
      {:ok, user_id}
    end
  end

  @doc """
  The user a token is valid for `grant` for, while their account still exists and isn't
  disabled; else why not.
  """
  @spec authenticate(String.t(), grant()) :: {:ok, User.t()} | {:error, String.t()}
  def authenticate(token, grant) do
    with {:ok, user_id} <- verify(token, grant) do
      case Repo.get(User, user_id) do
        %User{disabled: false} = user -> {:ok, user}
        %User{} -> {:error, "account disabled"}
        nil -> {:error, "no such account"}
      end
    end
  end

  @doc "The grant a media token on this path must carry; nil where media tokens aren't accepted."
  @spec grant_for_path(String.t()) :: grant() | nil
  def grant_for_path(path) do
    cond do
      match = Regex.run(~r"\A/api/v1/sessions/([0-9a-f-]{36})/[^/]+\z", path) ->
        {:session, Enum.at(match, 1)}

      match = Regex.run(~r"\A/api/v1/downloads/([0-9a-f-]{36})/file\z", path) ->
        {:download, Enum.at(match, 1)}

      match = Regex.run(~r"\A/api/v1/files/(\d{1,18})/stream\z", path) ->
        {:file, String.to_integer(Enum.at(match, 1))}

      match = Regex.run(~r"\A/api/v1/files/(\d{1,18})/(?:subtitles|fonts)/[^/]+\z", path) ->
        {:subtitles, String.to_integer(Enum.at(match, 1))}

      match = Regex.run(~r"\A/api/v1/files/(\d{1,18})/trickplay(?:/[^/]+)?\z", path) ->
        {:trickplay, String.to_integer(Enum.at(match, 1))}

      match = Regex.run(~r"\A/api/v1/files/(\d{1,18})/chapters/[^/]+\z", path) ->
        {:chapters, String.to_integer(Enum.at(match, 1))}

      Regex.match?(~r"\A/api/v1/items/\d{1,18}/(?:images/[^/]+|people/\d{1,4}/image)\z", path) ->
        images()

      true ->
        nil
    end
  end

  defp code({:session, _id}), do: "s"
  defp code({:download, _id}), do: "d"
  defp code({:file, _id}), do: "f"
  defp code({:subtitles, _id}), do: "t"
  defp code({:trickplay, _id}), do: "k"
  defp code({:chapters, _id}), do: "c"
  defp code({:images, _all}), do: "i"

  defp lifetime({:images, _all}), do: @images_lifetime_s
  defp lifetime(_grant), do: @lifetime_s

  defp mac(key, {_kind, resource} = grant, iat, user_id) do
    :crypto.mac(:hmac, :sha256, key, "v1|#{code(grant)}|#{resource}|#{iat}|#{user_id}")
    |> binary_part(0, @mac_bytes)
    |> Base.url_encode64(padding: false)
  end

  # {kid, key}, derived once and kept for the VM's life.
  defp key do
    case :persistent_term.get(__MODULE__, nil) do
      nil ->
        secret = Application.fetch_env!(:thalia, ThaliaWeb.Endpoint)[:secret_key_base]
        key = Plug.Crypto.KeyGenerator.generate(secret, "thalia media tokens", length: 32)
        kid = :crypto.hash(:sha256, key) |> Base.url_encode64(padding: false) |> binary_part(0, 8)
        :persistent_term.put(__MODULE__, {kid, key})
        {kid, key}

      derived ->
        derived
    end
  end
end
