defmodule ThaliaWeb.OAuth.AuthorizeHTML do
  @moduledoc "The pages `/oauth/authorize` shows: asking to allow an app, and errors."
  use ThaliaWeb, :html

  @doc """
  Asks whether to let an app sign in. The form posts the original request
  back, with `decision` allow or deny (see `AuthorizeController.consent/2`).
  """
  def consent(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} bare>
      <h1 id="oauth-consent" class="font-display text-2xl">Allow {@client.name}?</h1>
      <p class="mt-2 text-muted">
        Signed in as <b class="text-ink">{@user.username}</b>. It will return to <code class="text-ink">{@returns_to}</code>.
      </p>

      <p class="mt-4">It will be able to:</p>
      <ul id="oauth-consent-grants" class="mt-1 list-disc pl-5 text-sm">
        <li :for={grant <- @grants}>{grant}</li>
      </ul>

      <.form for={%{}} id="oauth-consent-form" action={~p"/oauth/authorize"} method="post">
        <input :for={{name, value} <- @params} type="hidden" name={name} value={value} />
        <div class="mt-6 flex gap-2">
          <.button id="consent-allow" name="decision" value="allow" variant="primary">
            Allow
          </.button>
          <.button id="consent-deny" name="decision" value="deny" variant="ghost">
            Deny
          </.button>
        </div>
      </.form>

      <p class="mt-6 text-xs text-muted">
        Only allow apps you trust. You can sign it out later from your account's Devices page.
      </p>
    </Layouts.app>
    """
  end

  def error(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} bare>
      <h1 id="oauth-error" class="font-display text-2xl">Can't sign in</h1>
      <p class="mt-2 text-muted">{@description}</p>
      <p class="mt-4 text-sm text-muted">
        Go back to the app and try again. If this keeps happening, the app may need updating.
      </p>
    </Layouts.app>
    """
  end
end
