defmodule ThaliaWeb.MediaHelpersTest do
  use ExUnit.Case, async: true

  import ThaliaWeb.MediaHelpers

  alias Thalia.Media.{Item, MediaFile, MediaStream, WatchState}

  describe "paths" do
    test "item_path/1 leads movies and shows to their pages and episodes to the player" do
      assert item_path(%Item{type: :movie, id: 1}) == "/movies/1"
      assert item_path(%Item{type: :show, id: 2}) == "/shows/2"
      assert item_path(%Item{type: :season, id: 3, parent_id: 2}) == "/shows/2?season=3"
      assert item_path(%Item{type: :episode, id: 4}) == "/watch/4"
    end

    test "play_path/1 plays a show's next episode through /play" do
      assert play_path(%Item{type: :show, id: 2}) == "/play/2"
      assert play_path(%Item{type: :season, id: 3}) == nil
    end

    test "image_url/3 only offers artwork the item has" do
      item = %Item{id: 5, images: [:poster]}
      assert image_url(item, :poster, 160) == "/media/items/5/images/poster?width=160"
      assert image_url(item, :backdrop, 1920) == nil
    end

    test "parse_id/1 accepts positive integers only" do
      assert parse_id("12") == 12
      assert parse_id("0") == nil
      assert parse_id("12abc") == nil
      assert parse_id(nil) == nil
    end
  end

  describe "text" do
    test "item_subtitle/1" do
      assert item_subtitle(%Item{type: :movie, year: 2019, duration_ms: 112 * 60_000}) ==
               "2019 · 1h 52m"

      assert item_subtitle(%Item{type: :show, child_count: 3, episode_count: 24}) ==
               "3 seasons · 24 episodes"

      assert item_subtitle(%Item{type: :show, child_count: 1, episode_count: 1}) ==
               "1 season · 1 episode"
    end

    test "format_duration/1" do
      assert format_duration(45 * 60_000) == "45m"
      assert format_duration(125 * 60_000) == "2h 5m"
    end

    test "progress/1 and time_left/1 for something part-way through" do
      item = %Item{duration_ms: 100_000, watch: %WatchState{position_ms: 25_000}}
      assert progress(item) == 0.25
      assert progress(%Item{duration_ms: 100_000, watch: %WatchState{}}) == nil
      assert progress(%Item{}) == nil

      assert time_left(%Item{duration_ms: 60 * 60_000, watch: %WatchState{position_ms: 60_000}}) ==
               "59m left"
    end

    test "episode_label/1 and season_label/1" do
      assert episode_label(%Item{season_number: 2, episode_number: 5}) == "S2 · E5"
      assert episode_label(%Item{season_number: 0, episode_number: 3}) == "Special 3"
      assert episode_label(%Item{}) == ""
      assert season_label(%Item{season_number: 0}) == "Specials"
      assert season_label(%Item{season_number: 4}) == "Season 4"
    end

    test "initials/1 skips leading articles" do
      assert initials("The Long Goodbye") == "LG"
      assert initials("alien") == "A"
    end

    test "ago/2" do
      now = ~U[2026-11-22 12:00:00Z]
      assert ago(nil) == "–"
      assert ago(~U[2026-11-22 11:59:50Z], now) == "just now"
      assert ago(~U[2026-11-22 11:55:00Z], now) == "5 minutes ago"
      assert ago(~U[2026-11-19 12:00:00Z], now) == "3 days ago"
      assert ago(~U[2026-11-22 14:00:00Z], now) == "in 2 hours"
    end

    test "file_badges/1 sums up a file" do
      file = %MediaFile{
        size_bytes: 23_900_000_000,
        streams: [
          %MediaStream{
            stream_index: 0,
            type: :video,
            codec: "hevc",
            height: 2160,
            dynamic_range: :hdr10
          },
          %MediaStream{stream_index: 1, type: :audio, channel_layout: "5.1", default: true}
        ]
      }

      assert file_badges(file) == ["4K", "HEVC", "HDR10", "5.1", "23.9 GB"]
    end

    test "interval_label/1" do
      assert interval_label(60) == "every hour"
      assert interval_label(360) == "every 6 hours"
      assert interval_label(90) == "every 90 minutes"
      assert interval_label(10_080) == "every week"
    end

    test "error_message/1" do
      assert error_message(:not_implemented) == "That isn't implemented yet."
    end
  end
end
