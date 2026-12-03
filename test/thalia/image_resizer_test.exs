defmodule Thalia.ImageResizerTest do
  use ExUnit.Case, async: true

  alias Thalia.ImageResizer

  @moduletag :tmp_dir

  @fixtures Path.expand("../support/fixtures/images", __DIR__)

  # A copy of a fixture under a name of its own: results are kept by the source's name.
  defp image!(dir, fixture) do
    path = Path.join(dir, "#{System.unique_integer([:positive])}#{Path.extname(fixture)}")
    File.cp!(Path.join(@fixtures, fixture), path)
    path
  end

  # [width, height] from a PNG's IHDR chunk or a JPEG's start-of-frame segment
  defp size(path), do: path |> File.read!() |> dimensions()

  defp dimensions(<<0x89, "PNG", _::binary-4, _length::32, "IHDR", w::32, h::32, _::binary>>),
    do: [w, h]

  defp dimensions(<<0xFF, 0xD8, segments::binary>>), do: frame(segments)

  # SOF0..SOF15, except DHT (C4), JPG (C8) and DAC (CC), which share the range
  defp frame(<<0xFF, marker, _length::16, _precision, h::16, w::16, _::binary>>)
       when marker in 0xC0..0xCF and marker not in [0xC4, 0xC8, 0xCC],
       do: [w, h]

  defp frame(<<0xFF, _marker, length::16, rest::binary>>),
    do: frame(binary_part(rest, length - 2, byte_size(rest) - (length - 2)))

  test "scales down keeping the aspect ratio, and keeps the result", %{tmp_dir: dir} do
    source = image!(dir, "800x400.jpg")

    assert {:ok, scaled} = ImageResizer.resize(source, {200, nil})
    assert Path.extname(scaled) == ".jpg"
    assert size(scaled) == [200, 100]

    # Kept: asking again doesn't scale it again
    %{mtime: made} = File.stat!(scaled)
    assert {:ok, ^scaled} = ImageResizer.resize(source, {200, nil})
    assert %{mtime: ^made} = File.stat!(scaled)
  end

  test "never scales up, and PNGs stay PNG", %{tmp_dir: dir} do
    source = image!(dir, "100x50.png")

    assert {:ok, scaled} = ImageResizer.resize(source, {400, nil})
    assert Path.extname(scaled) == ".png"
    assert size(scaled) == [100, 50]
  end

  test "fits a box, whichever side bounds it, or a height alone", %{tmp_dir: dir} do
    source = image!(dir, "680x1000.jpg")

    # What the iOS app asks for a poster: 600x900, of which the width bounds this one.
    assert {:ok, scaled} = ImageResizer.resize(source, {600, 900})
    assert size(scaled) == [600, 882]

    assert {:ok, tall} = ImageResizer.resize(source, {nil, 500})
    assert [_width, 500] = size(tall)
  end

  test "says why a broken image can't be scaled", %{tmp_dir: dir} do
    source = Path.join(dir, "#{System.unique_integer([:positive])}.jpg")
    File.write!(source, "not an image")

    assert {:error, message} = ImageResizer.resize(source, {200, nil})
    assert message =~ "libvips could not scale #{source}"
  end
end
