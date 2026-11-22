defmodule Thalia.AccountsTest do
  use Thalia.DataCase

  alias Thalia.Accounts

  import Thalia.AccountsFixtures
  alias Thalia.Accounts.{User, UserToken, UserNotifier}

  describe "get_user_by_username/1" do
    test "does not return the user if the username does not exist" do
      refute Accounts.get_user_by_username("unknown")
    end

    test "returns the user if the username exists" do
      %{id: id} = user = user_fixture()
      assert %User{id: ^id} = Accounts.get_user_by_username(user.username)
    end
  end

  describe "get_user_by_username_and_password/2" do
    test "does not return the user if the username does not exist" do
      refute Accounts.get_user_by_username_and_password("unknown", "hello world!")
    end

    test "does not return the user if the password is not valid" do
      user = user_fixture()
      refute Accounts.get_user_by_username_and_password(user.username, "invalid")
    end

    test "returns the user if the username and password are valid" do
      %{id: id} = user = user_fixture()

      assert %User{id: ^id} =
               Accounts.get_user_by_username_and_password(user.username, valid_user_password())
    end
  end

  describe "get_user!/1" do
    test "raises if id is invalid" do
      assert_raise Ecto.NoResultsError, fn ->
        Accounts.get_user!(-1)
      end
    end

    test "returns the user with the given id" do
      %{id: id} = user = user_fixture()
      assert %User{id: ^id} = Accounts.get_user!(user.id)
    end
  end

  describe "register_user/1" do
    test "requires username and password" do
      {:error, changeset} = Accounts.register_user(%{})

      assert %{username: ["can't be blank"], password: ["can't be blank"]} =
               errors_on(changeset)

      refute Map.has_key?(errors_on(changeset), :email)
    end

    test "validates username format and length" do
      {:error, changeset} = Accounts.register_user(%{username: "a b", password: "short"})

      assert "only letters, numbers and underscores" in errors_on(changeset).username
      assert "should be at least 12 character(s)" in errors_on(changeset).password
    end

    test "validates username uniqueness, case-insensitively" do
      %{username: username} = user_fixture()
      {:error, changeset} = Accounts.register_user(valid_user_attributes(username: username))
      assert "has already been taken" in errors_on(changeset).username

      {:error, changeset} =
        Accounts.register_user(valid_user_attributes(username: String.upcase(username)))

      assert "has already been taken" in errors_on(changeset).username
    end

    test "registers users without an email" do
      {:ok, user} = Accounts.register_user(valid_user_attributes(email: ""))
      assert is_nil(user.email)
      assert is_binary(user.hashed_password)
      assert is_nil(user.password)

      # many users may have no email
      assert {:ok, _} = Accounts.register_user(valid_user_attributes())
    end

    test "registers users with an optional email" do
      email = unique_user_email()
      {:ok, user} = Accounts.register_user(valid_user_attributes(email: email))
      assert user.email == email
    end

    test "validates the optional email when given" do
      {:error, changeset} = Accounts.register_user(valid_user_attributes(email: "not valid"))
      assert "must have the @ sign and no spaces" in errors_on(changeset).email

      %{email: email} = user_fixture(email: unique_user_email())
      {:error, changeset} = Accounts.register_user(valid_user_attributes(email: email))
      assert "has already been taken" in errors_on(changeset).email
    end
  end

  describe "sudo_mode?/2" do
    test "validates the authenticated_at time" do
      now = DateTime.utc_now()

      assert Accounts.sudo_mode?(%User{authenticated_at: DateTime.utc_now()})
      assert Accounts.sudo_mode?(%User{authenticated_at: DateTime.add(now, -19, :minute)})
      refute Accounts.sudo_mode?(%User{authenticated_at: DateTime.add(now, -21, :minute)})

      # minute override
      refute Accounts.sudo_mode?(
               %User{authenticated_at: DateTime.add(now, -11, :minute)},
               -10
             )

      # not authenticated
      refute Accounts.sudo_mode?(%User{})
    end
  end

  describe "update_user_email/2" do
    setup do
      %{user: user_fixture()}
    end

    test "sets, changes and removes the email", %{user: user} do
      email = unique_user_email()
      assert {:ok, user} = Accounts.update_user_email(user, %{"email" => email})
      assert user.email == email

      other = unique_user_email()
      assert {:ok, user} = Accounts.update_user_email(user, %{"email" => other})
      assert user.email == other

      assert {:ok, user} = Accounts.update_user_email(user, %{"email" => ""})
      assert is_nil(user.email)
      assert is_nil(Repo.get!(User, user.id).email)
    end

    test "validates email", %{user: user} do
      {:error, changeset} = Accounts.update_user_email(user, %{"email" => "with spaces"})
      assert "must have the @ sign and no spaces" in errors_on(changeset).email

      %{email: taken} = user_fixture(email: unique_user_email())
      {:error, changeset} = Accounts.update_user_email(user, %{"email" => taken})
      assert "has already been taken" in errors_on(changeset).email
    end
  end

  describe "change_user_password/3" do
    test "returns a user changeset" do
      assert %Ecto.Changeset{} = changeset = Accounts.change_user_password(%User{})
      assert changeset.required == [:password]
    end

    test "allows fields to be set" do
      changeset =
        Accounts.change_user_password(
          %User{},
          %{"password" => "new valid password"},
          hash_password: false
        )

      assert changeset.valid?
      assert get_change(changeset, :password) == "new valid password"
      assert is_nil(get_change(changeset, :hashed_password))
    end
  end

  describe "update_user_password/2" do
    setup do
      %{user: user_fixture()}
    end

    test "validates password", %{user: user} do
      {:error, changeset} =
        Accounts.update_user_password(user, %{
          password: "not valid",
          password_confirmation: "another"
        })

      assert %{
               password: ["should be at least 12 character(s)"],
               password_confirmation: ["does not match password"]
             } = errors_on(changeset)
    end

    test "validates maximum values for password for security", %{user: user} do
      too_long = String.duplicate("db", 100)
      {:error, changeset} = Accounts.update_user_password(user, %{password: too_long})
      assert "should be at most 72 character(s)" in errors_on(changeset).password
    end

    test "updates the password", %{user: user} do
      {:ok, {user, expired_tokens}} =
        Accounts.update_user_password(user, %{password: "new valid password"})

      assert expired_tokens == []
      assert is_nil(user.password)
      assert Accounts.get_user_by_username_and_password(user.username, "new valid password")
    end

    test "deletes all tokens for the given user", %{user: user} do
      _ = Accounts.generate_user_session_token(user)
      {:ok, {_, _}} = Accounts.update_user_password(user, %{password: "new valid password"})
      refute Repo.get_by(UserToken, user_id: user.id)
    end
  end

  describe "generate_user_session_token/1" do
    setup do
      %{user: user_fixture()}
    end

    test "generates a token", %{user: user} do
      token = Accounts.generate_user_session_token(user)
      assert user_token = Repo.get_by(UserToken, token: token)
      assert user_token.context == "session"
      assert user_token.authenticated_at != nil

      # Creating the same token for another user should fail
      assert_raise Ecto.ConstraintError, fn ->
        Repo.insert!(%UserToken{
          token: user_token.token,
          user_id: user_fixture().id,
          context: "session"
        })
      end
    end

    test "duplicates the authenticated_at of given user in new token", %{user: user} do
      user = %{user | authenticated_at: DateTime.add(DateTime.utc_now(:second), -3600)}
      token = Accounts.generate_user_session_token(user)
      assert user_token = Repo.get_by(UserToken, token: token)
      assert user_token.authenticated_at == user.authenticated_at
      assert DateTime.compare(user_token.inserted_at, user.authenticated_at) == :gt
    end
  end

  describe "get_user_by_session_token/1" do
    setup do
      user = user_fixture()
      token = Accounts.generate_user_session_token(user)
      %{user: user, token: token}
    end

    test "returns user by token", %{user: user, token: token} do
      assert {session_user, token_inserted_at} = Accounts.get_user_by_session_token(token)
      assert session_user.id == user.id
      assert session_user.authenticated_at != nil
      assert token_inserted_at != nil
    end

    test "does not return user for invalid token" do
      refute Accounts.get_user_by_session_token("oops")
    end

    test "does not return user for expired token", %{token: token} do
      dt = ~N[2020-01-01 00:00:00]
      {1, nil} = Repo.update_all(UserToken, set: [inserted_at: dt, authenticated_at: dt])
      refute Accounts.get_user_by_session_token(token)
    end
  end

  describe "delete_user_session_token/1" do
    test "deletes the token" do
      user = user_fixture()
      token = Accounts.generate_user_session_token(user)
      assert Accounts.delete_user_session_token(token) == :ok
      refute Accounts.get_user_by_session_token(token)
    end
  end

  describe "UserNotifier.deliver_notification/3" do
    test "skips users without an email" do
      user = user_fixture()
      assert {:ok, :no_email} = UserNotifier.deliver_notification(user, "Hi", "Body")
    end

    test "sends to users with an email" do
      email = unique_user_email()
      user = user_fixture(email: email)
      assert {:ok, sent} = UserNotifier.deliver_notification(user, "Hi", "Body")
      assert sent.to == [{user.username, email}]
      assert sent.subject == "Hi"
    end
  end

  describe "inspect/2 for the User module" do
    test "does not include password" do
      refute inspect(%User{password: "123456"}) =~ "password: \"123456\""
    end
  end
end
