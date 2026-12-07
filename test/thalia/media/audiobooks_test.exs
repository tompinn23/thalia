defmodule Thalia.Media.AudiobooksTest do
  # Not async: the scan reads the library from other processes.
  use Thalia.DataCase

  import Thalia.AccountsFixtures
  import Thalia.AudiobookFixtures

  alias Thalia.Media
  alias Thalia.Media.Item
  alias Thalia.Metadata.Images

  setup do
    %{library: audiobook_library_fixture(), scope: user_scope_fixture()}
  end

  defp book(title), do: Repo.get_by!(Item, type: :audiobook, title: title)

  test "a scan makes one item per book, from tags and folders", %{library: library, scope: scope} do
    page = Media.list_library_items(scope, library.id)

    assert [
             %Item{title: "Second", author: "Ann Author", duration_ms: second_ms},
             %Item{
               title: "The First Book",
               author: "Ann Author",
               narrator: "Ned Narrator",
               duration_ms: first_ms,
               overview: "A book about the beginning.",
               genres: ["Fantasy", "Adventure"],
               images: [:poster]
             }
           ] = Enum.sort_by(page.items, & &1.title)

    # Both parts, one after the other.
    assert_in_delta first_ms, 5_000, 200
    assert_in_delta second_ms, 4_000, 200
  end

  test "a book's parts play in order, with chapters on the book's timeline", %{scope: scope} do
    %{parts: parts, chapters: chapters} = Media.get_book(scope, book("The First Book").id)

    assert [%{title: "The Beginning", start_ms: 0}, %{title: "The Ending", start_ms: start}] =
             parts

    assert_in_delta start, 3_000, 200
    assert [%{title: "The Beginning"}, %{title: "The Ending", part: 1}] = chapters

    %{parts: [_one], chapters: chapters} = Media.get_book(scope, book("Second").id)
    assert [%{title: "Start", end_ms: 2_000}, %{title: "Finish", start_ms: 2_000}] = chapters
  end

  test "artwork: a cover file in the book's folder, else the picture inside the file" do
    {:ok, folder_cover} = Images.source(book("The First Book").id, "poster")
    assert String.ends_with?(folder_cover, "/The First Book/cover.jpg")

    {:ok, embedded} = Images.source(book("Second").id, "poster")
    assert String.starts_with?(embedded, "attached-pic:")
    assert {:ok, jpeg} = Images.file(embedded)
    assert <<0xFF, 0xD8, _::binary>> = File.read!(jpeg)
  end

  test "progress through a book is a position on its whole timeline", %{scope: scope} do
    id = book("The First Book").id

    # 3.5 s is in the second part; under the minute a resume needs, so it's kept as 0.
    assert {:ok, %{watch: %{played: false}}} = Media.report_progress(scope, id, 3_500)
    # 4.8 s of 5 s: in the last minute and past 90%.
    assert {:ok, %{watch: %{played: true, play_count: 1}}} =
             Media.report_progress(scope, id, 4_800)
  end

  test "playing a book without a part asked for streams its first part", %{scope: scope} do
    %{parts: [first | _]} = Media.get_book(scope, book("The First Book").id)

    {:ok, request} =
      Media.PlaybackRequest.new(%{
        "media_tokens" => false,
        "device" => %{
          "name" => "browser",
          "codecs" => %{"aac" => %{}},
          "direct_play" => [],
          "streaming" => %{"protocol" => "hls", "segments" => ["ts"], "codecs" => ["aac"]}
        }
      })

    assert {:ok, %{file_id: file_id, method: :transcode, session: session}} =
             Media.start_playback(scope, book("The First Book").id, request)

    assert file_id == first.file.id
    :ok = Thalia.Transcode.close_session(scope, session)
  end
end
