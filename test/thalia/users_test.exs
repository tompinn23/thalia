defmodule Thalia.UsersTest do
  use Thalia.DataCase

  import Thalia.AccountsFixtures

  alias Thalia.Accounts
  alias Thalia.Users

  setup do
    admin = admin_fixture()
    %{admin: admin, scope: user_scope_fixture(admin)}
  end

  test "creates accounts with the role given", %{scope: scope} do
    {:ok, user} =
      Users.create_user(scope, %{
        "username" => "newbie",
        "password" => valid_user_password(),
        "role" => "admin"
      })

    assert user.role == "admin"

    assert {:error, changeset} =
             Users.create_user(scope, %{
               "username" => "x",
               "password" => "short",
               "role" => "owner"
             })

    assert %{username: _, password: _, role: _} = errors_on(changeset)
  end

  test "keeps one working admin", %{admin: admin, scope: scope} do
    assert Users.update_user(scope, admin.id, %{"role" => "user"}) == {:error, :last_admin}
    assert Users.update_user(scope, admin.id, %{"disabled" => true}) == {:error, :last_admin}
    assert Users.delete_user(scope, admin.id) == {:error, :last_admin}

    other = admin_fixture()
    assert {:ok, %{role: "user"}} = Users.update_user(scope, admin.id, %{"role" => "user"})
    assert Users.delete_user(scope, other.id) == {:error, :last_admin}
  end

  test "disabling an account signs it out", %{scope: scope} do
    user = user_fixture()
    token = Accounts.generate_user_session_token(user)

    assert {:ok, %{disabled: true}} = Users.update_user(scope, user.id, %{"disabled" => true})
    assert Accounts.get_user_by_session_token(token) == nil
  end
end
