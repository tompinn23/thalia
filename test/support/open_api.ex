defmodule ThaliaWeb.OpenAPI do
  @moduledoc """
  Contract tests: check that what the API sends matches calliope's
  priv/openapi.yaml, so existing clients keep working.

      import ThaliaWeb.OpenAPI

      assert_schema(json_response(conn, 200), "ItemPage")
      assert_schema(ItemJSON.data(item), "Item")

  The spec is OpenAPI 3.1, whose schemas are JSON Schema, so it is checked
  with a JSON Schema validator (ex_json_schema). Data is round-tripped through
  JSON first, so atom keys and values are checked as the client would see them.
  """

  import ExUnit.Assertions

  @spec_path Path.expand("../../priv/openapi.yaml", __DIR__)

  @doc "Fails the test unless `data` matches `components/schemas/<name>`."
  def assert_schema(data, name) do
    json = data |> Jason.encode!() |> Jason.decode!()

    case ExJsonSchema.Validator.validate_fragment(root(), "#/components/schemas/#{name}", json) do
      :ok ->
        data

      {:error, errors} ->
        flunk("""
        Doesn't match the #{name} schema in priv/openapi.yaml:

        #{Enum.map_join(errors, "\n", fn {message, path} -> "  #{path}: #{message}" end)}

        Data:
        #{inspect(json, pretty: true)}
        """)
    end
  end

  # Parsing and resolving 4,600 lines of YAML takes a moment, so do it once
  # per test run and keep it in :persistent_term.
  defp root do
    case :persistent_term.get(__MODULE__, nil) do
      nil ->
        root =
          @spec_path
          |> YamlElixir.read_from_file!()
          |> Map.put("$schema", "http://json-schema.org/draft-07/schema#")
          |> ExJsonSchema.Schema.resolve()

        :persistent_term.put(__MODULE__, root)
        root

      root ->
        root
    end
  end
end
