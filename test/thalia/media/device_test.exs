defmodule Thalia.Media.DeviceTest do
  use ExUnit.Case, async: true

  alias Thalia.Media.PlaybackRequest

  defp codecs(codecs), do: PlaybackRequest.new(%{"device" => %{"codecs" => codecs}})

  test "accepts well-typed codec limits" do
    assert {:ok, _request} =
             codecs(%{
               "h264" => %{
                 "profiles" => ["high"],
                 "maxLevel" => 52,
                 "maxFrameRate" => 59.94,
                 "interlaced" => false,
                 "dynamicRange" => ["SDR", "HDR10"]
               },
               "aac" => %{}
             })
  end

  test "refuses codec limits of the wrong type, empty lists and unknown names" do
    for limits <- [
          %{"maxWidth" => "abc"},
          %{"maxWidth" => 0},
          %{"maxFrameRate" => "60"},
          %{"interlaced" => "no"},
          %{"profiles" => []},
          %{"dynamicRange" => ["HDR11"]},
          %{"maxSize" => 1}
        ] do
      assert {:error, changeset} = codecs(%{"h264" => limits}), inspect(limits)
      assert [codecs: {"h264 " <> _message, []}] = changeset.changes.device.errors
    end

    assert {:error, _changeset} = codecs(%{"h264" => 1})
  end
end
