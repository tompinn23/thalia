defmodule Thalia.Accounts.UserNotifier do
  import Swoosh.Email

  alias Thalia.Mailer
  alias Thalia.Accounts.User

  @doc """
  Sends a notification email to the user.

  Email is optional, so users without an address are skipped and
  `{:ok, :no_email}` is returned.
  """
  def deliver_notification(%User{email: email} = user, subject, body)
      when is_binary(email) and email != "" do
    email =
      new()
      |> to({user.username, email})
      |> from({"Thalia", "contact@example.com"})
      |> subject(subject)
      |> text_body(body)

    with {:ok, _metadata} <- Mailer.deliver(email) do
      {:ok, email}
    end
  end

  def deliver_notification(%User{}, _subject, _body), do: {:ok, :no_email}
end
