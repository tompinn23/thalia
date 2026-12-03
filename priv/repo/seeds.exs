# Script for populating the database. You can run it as:
#
#     mix run priv/repo/seeds.exs
#
# It is also run by `mix ecto.setup` and `mix ecto.reset`.
#
# Creates an admin account, so the /admin pages can be used before first-run
# setup (Thalia.Setup) is implemented. Choose the name and password with
# environment variables, or take the defaults:
#
#     THALIA_ADMIN=admin THALIA_ADMIN_PASSWORD="a long password" mix run priv/repo/seeds.exs
#
# In a release (no mix), `thalia.sh create-admin <name>` does the same (Thalia.Release).

username = System.get_env("THALIA_ADMIN", "admin")
password = System.get_env("THALIA_ADMIN_PASSWORD", "password01")
Thalia.Release.make_admin(username, password)
