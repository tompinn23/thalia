defmodule Thalia.Metadata.Nfo do
  @moduledoc """
  Kodi .nfo text as plain element maps. Parsed with `:xmerl_sax_parser`, not `:xmerl_scan`:
  tag names stay strings (no atoms from untrusted files) and entity declarations are
  refused (no XXE).
  """

  @typedoc "An XML element. `name` is lowercased; `text` is its own character data, trimmed."
  @type element :: %{
          name: String.t(),
          attrs: %{String.t() => String.t()},
          text: String.t(),
          children: [element()]
        }

  @xml_declaration ~r/^\s*<\?xml[^>]*\?>/
  # An & that doesn't start an XML entity or character reference: real NFOs have them
  # unescaped in URLs (?tab=series&id=78804), which strict XML rejects.
  @bare_ampersand ~r/&(?!(?:amp|lt|gt|quot|apos|#[0-9]+|#x[0-9a-fA-F]+);)/

  @doc """
  The top-level elements of an NFO's text (several for multi-episode NFOs). Wrapped in
  `<nfo>` so several roots still parse.
  """
  @spec parse(String.t()) :: {:ok, [element()]} | {:error, String.t()}
  def parse(text) do
    body =
      text
      |> String.replace(<<0xFEFF::utf8>>, "")
      |> String.replace(@xml_declaration, "", global: false)
      |> String.replace(@bare_ampersand, "&amp;")

    options = [
      :disallow_entities,
      {:external_entities, :none},
      {:event_fun, &event/3},
      {:event_state, [open(~c"")]}
    ]

    case :xmerl_sax_parser.stream("<nfo>" <> body <> "</nfo>", options) do
      {:ok, [%{children: [wrapper]}], _rest} -> {:ok, wrapper.children}
      {_tag, _location, reason, _end_tags, _state} -> {:error, "not XML: #{inspect(reason)}"}
    end
  end

  # The event state is the stack of open elements, innermost first, under a nameless
  # sentinel that ends up holding the <nfo> wrapper. Text and children build up reversed.
  defp event({:startElement, _uri, local_name, _qname, attrs}, _location, stack) do
    attrs =
      Map.new(attrs, fn {_uri, _prefix, name, value} -> {to_string(name), to_string(value)} end)

    [%{open(local_name) | attrs: attrs} | stack]
  end

  defp event({:characters, chars}, _location, [top | rest]) do
    [%{top | text: [top.text | chars]} | rest]
  end

  defp event({:endElement, _uri, _local_name, _qname}, _location, [done, parent | rest]) do
    done = %{
      done
      | text: done.text |> IO.chardata_to_string() |> String.trim(),
        children: Enum.reverse(done.children)
    }

    [%{parent | children: [done | parent.children]} | rest]
  end

  defp event(_other, _location, stack), do: stack

  defp open(name) do
    %{name: name |> to_string() |> String.downcase(), attrs: %{}, text: [], children: []}
  end
end
