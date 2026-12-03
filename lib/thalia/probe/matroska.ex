defmodule Thalia.Probe.Matroska do
  @moduledoc """
  Whether a Matroska file has Cues (its keyframe index), found where FFmpeg's demuxer looks for
  them: listed in a SeekHead (following SeekHeads that list others), or the Cues element itself
  before the first Cluster. Reads element headers and SeekHeads, a few KB, not the Cues.

  Without Cues FFmpeg's first seek reads the packets instead, through the whole file, so
  `Thalia.Probe.index_keyframes/2` asks this first.
  """

  import Bitwise

  @ebml 0x1A45DFA3
  @segment 0x18538067
  @seek_head 0x114D9B74
  @seek 0x4DBB
  @seek_id 0x53AB
  @seek_position 0x53AC
  @cues 0x1C53BB6B
  @cluster 0x1F43B675

  # Longest element header: a 4-byte ID and an 8-byte size.
  @max_header 12

  @doc "Whether `path` is Matroska with Cues; false for any other file."
  @spec cues?(String.t()) :: {:ok, boolean()} | {:error, File.posix()}
  def cues?(path) do
    File.open(path, [:read, :binary, :raw], fn io ->
      with {@ebml, size, header} <- header_at(io, 0),
           {@segment, _size, segment_header} <- header_at(io, header + size) do
        segment_start = header + size + segment_header
        level1_cues?(io, segment_start, segment_start, MapSet.new())
      else
        _not_matroska -> false
      end
    end)
  end

  # Walks the Segment's top-level elements up to the first Cluster.
  defp level1_cues?(io, segment_start, pos, seen) do
    case header_at(io, pos) do
      {@cues, _size, _header} ->
        true

      {@seek_head, size, header} when is_integer(size) ->
        seek_head_cues?(io, segment_start, pos, seen) or
          level1_cues?(io, segment_start, pos + header + size, MapSet.put(seen, pos))

      {id, size, header} when id != @cluster and is_integer(size) ->
        level1_cues?(io, segment_start, pos + header + size, seen)

      _cluster_unknown_size_or_end ->
        false
    end
  end

  # Whether the SeekHead at `pos` lists Cues, or lists another SeekHead that does.
  defp seek_head_cues?(io, segment_start, pos, seen) do
    {@seek_head, size, header} = header_at(io, pos)

    # Entries without both fields are skipped, as FFmpeg does.
    seeks =
      for {@seek, seek} <- elements(read(io, pos + header, size)),
          fields = Map.new(elements(seek)),
          is_binary(fields[@seek_id]) and is_binary(fields[@seek_position]) do
        {:binary.decode_unsigned(fields[@seek_id]),
         :binary.decode_unsigned(fields[@seek_position])}
      end

    Enum.any?(seeks, fn {id, _position} -> id == @cues end) or
      Enum.any?(seeks, fn {id, position} ->
        target = segment_start + position

        id == @seek_head and target not in seen and
          match?({@seek_head, _size, _header}, header_at(io, target)) and
          seek_head_cues?(io, segment_start, target, MapSet.put(seen, pos))
      end)
  end

  defp read(io, pos, size) do
    case :file.pread(io, pos, size) do
      {:ok, bytes} -> bytes
      :eof -> <<>>
    end
  end

  # The element header at `pos`: {id, data size or :unknown, header length}, or :eof.
  defp header_at(io, pos) do
    case :file.pread(io, pos, @max_header) do
      {:ok, bytes} -> header(bytes)
      :eof -> :eof
    end
  end

  defp header(<<first, _::binary>> = bytes) when first != 0 do
    id_length = vint_length(first)

    case bytes do
      <<id::size(^id_length * 8), size_first, _::binary>> when size_first != 0 ->
        size_length = vint_length(size_first)

        case bytes do
          <<_id::size(^id_length * 8), raw::size(^size_length * 8), _::binary>> ->
            mask = (1 <<< (7 * size_length)) - 1
            size = if (raw &&& mask) == mask, do: :unknown, else: raw &&& mask
            {id, size, id_length + size_length}

          _truncated ->
            :eof
        end

      _truncated ->
        :eof
    end
  end

  defp header(_bytes), do: :eof

  # The elements a master element's data holds, in order: [{id, data}], up to any that's
  # cut short.
  defp elements(bytes) do
    with {id, size, header} when is_integer(size) <- header(bytes),
         <<_header::binary-size(^header), data::binary-size(^size), rest::binary>> <- bytes do
      [{id, data} | elements(rest)]
    else
      _end_or_truncated -> []
    end
  end

  # A vint's length is one more than its first byte's leading zeros.
  defp vint_length(byte), do: 8 - trunc(:math.log2(byte))
end
