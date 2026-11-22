defmodule ThaliaWeb.UserLive.RegistrationTest do
  use ThaliaWeb.ConnCase

  import Phoenix.LiveViewTest
  import Thalia.AccountsFixtures

  alias Thalia.Accounts

  describe "Registration page" do
    test "renders registration page", %{conn: conn} do
      {:ok, lv, _html} = live(conn, ~p"/users/register")

      assert has_element?(lv, "#registration_form input[name='user[username]']")
      assert has_element?(lv, "#registration_form input[name='user[password]']")
      assert has_element?(lv, "#registration_form input[name='user[email]']")
    end

    test "redirects if already logged in", %{conn: conn} do
      result =
        conn
        |> log_in_user(user_fixture())
        |> live(~p"/users/register")
        |> follow_redirect(conn, ~p"/")

      assert {:ok, _conn} = result
    end

    test "renders errors for invalid data", %{conn: conn} do
      {:ok, lv, _html} = live(conn, ~p"/users/register")

      result =
        lv
        |> element("#registration_form")
        |> render_change(user: %{"username" => "a b", "email" => "with spaces"})

      assert result =~ "only letters, numbers and underscores"
      assert result =~ "must have the @ sign and no spaces"
    end
  end

  describe "register user" do
    test "creates account without email and redirects to log in", %{conn: conn} do
      {:ok, lv, _html} = live(conn, ~p"/users/register")

      username = unique_username()

      form =
        form(lv, "#registration_form",
          user: %{
            username: username,
            password: valid_user_password(),
            password_confirmation: valid_user_password(),
            email: ""
          }
        )

      {:ok, _lv, html} =
        render_submit(form)
        |> follow_redirect(conn, ~p"/users/log-in")

      assert html =~ "Account created"
      assert %{email: nil} = Accounts.get_user_by_username(username)
    end

    test "creates account with an optional email", %{conn: conn} do
      {:ok, lv, _html} = live(conn, ~p"/users/register")

      username = unique_username()
      email = unique_user_email()

      form =
        form(lv, "#registration_form",
          user: %{
            username: username,
            password: valid_user_password(),
            password_confirmation: valid_user_password(),
            email: email
          }
        )

      {:ok, _lv, _html} =
        render_submit(form)
        |> follow_redirect(conn, ~p"/users/log-in")

      assert %{email: ^email} = Accounts.get_user_by_username(username)
    end

    test "renders errors for duplicated username", %{conn: conn} do
      {:ok, lv, _html} = live(conn, ~p"/users/register")

      user = user_fixture()

      result =
        lv
        |> form("#registration_form",
          user: %{"username" => user.username, "password" => valid_user_password()}
        )
        |> render_submit()

      assert result =~ "has already been taken"
    end
  end

  describe "registration navigation" do
    test "redirects to login page when the Log in link is clicked", %{conn: conn} do
      {:ok, lv, _html} = live(conn, ~p"/users/register")

      {:ok, login_lv, _html} =
        lv
        |> element("main a", "Log in")
        |> render_click()
        |> follow_redirect(conn, ~p"/users/log-in")

      assert has_element?(login_lv, "#login_form_password")
    end
  end
end
