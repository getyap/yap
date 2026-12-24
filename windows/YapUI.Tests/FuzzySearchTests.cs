using System.Text.Json;
using Microsoft.UI.Xaml.Controls;

namespace YapUI.Tests;

public static class FuzzySearchTests
{
    private static string Ranges(string query, string text) =>
        FuzzySearch.Match(query, text) is { } match ? Show(match) : "none";

    private static string Show(FuzzyMatch match) => string.Join(" ", match.Ranges.Select(r => $"{r.Start}..{r.End}"));

    private static string Highlighted(string query, string text) =>
        string.Concat(FuzzySearch.Match(query, text)!.Ranges.Select(r => text.Substring(r.Start, r.Length)));

    public static void Register(Suite suite)
    {
        (string Name, string Query, string Text, string Expected)[] cases =
        [
            ("word start", "prox", "The proxy selects this account", "4..8"),
            ("ignores case", "PROX", "the proxy", "4..8"),
            ("initials", "gh pr", "Open the GitHub PR now", "9..10 12..13 16..18"),
            ("no match", "xyz", "proxy", "none"),
            ("empty query", "", "anything", "none"),
            ("blank query", " \t", "anything", "none"),
            ("empty text", "a", "", "none"),
            ("query longer than text", "hello", "hel", "none"),
            ("prefers a whole word", "run", "a brunch and run", "13..16"),
            ("skipped letter", "shorcut", "set the shortcut for it", "8..12 13..16"),
            ("UTF-16 offsets after an emoji", "caf", "👍 Café", "3..6"),
            ("accents matter", "é", "cafe", "none"),
            ("Japanese", "会議は", "明日の会議は何時", "3..6"),
            ("emoji", "👍", "ok 👍 done", "3..5"),
            ("lowercase longer than uppercase", "istanbul", "Trip to İstanbul", "8..16"),
            ("carriage return", "b", "a\r\nb", "3..4"),
            ("scattered letters", "release", "r xxxx e xxxx l xxxx e xxxx a xxxx s xxxx e", "none"),
        ];
        foreach (var (name, query, text, expected) in cases)
            suite.Add($"fuzzy: {name}", () => Check.Equal(expected, Ranges(query, text), $"\"{query}\" in \"{text}\""));

        suite.Add("fuzzy: tighter matches score higher", () => Check.That(
            FuzzySearch.Match("proxy", "proxy server")!.Score > FuzzySearch.Match("proxy", "pr ox y server")!.Score, "order"));
        suite.Add("fuzzy: queries past 64 characters", () =>
        {
            const string text = "the quick brown fox jumps over the lazy dog and then keeps on running through the forest";
            Check.Equal(text.Count(c => c != ' '), FuzzySearch.Match(text, text)!.Ranges.Sum(r => r.Length));
        });
        foreach (var query in new[] { "1", "09:4", ":", "12:30" })
            suite.Add($"fuzzy: \"{query}\" can be a time", () => Check.That(FuzzySearch.IsTimeQuery(query), query));
        foreach (var query in new[] { "", "12 30", "9am", "12:30 " })
            suite.Add($"fuzzy: \"{query}\" can't be a time", () => Check.That(!FuzzySearch.IsTimeQuery(query), query));

        suite.Add("fuzzy: same scores and ranges as the Rust core", () =>
        {
            using var golden = JsonDocument.Parse(Check.File("Golden", "fuzzy_search.json"));
            int matched = 0;
            foreach (var item in golden.RootElement.EnumerateArray())
            {
                var query = item.GetProperty("query").GetString()!;
                var text = item.GetProperty("text").GetString()!;
                var match = FuzzySearch.Match(query, text);
                bool expected = item.GetProperty("score").ValueKind == JsonValueKind.Number;
                Check.Equal(expected, match is not null, $"\"{query}\" matches \"{text}\"");
                if (match is null) continue;
                matched++;
                Check.Equal(item.GetProperty("score").GetInt32(), match.Score, $"score of \"{query}\" in \"{text}\"");
                var ranges = item.GetProperty("ranges").EnumerateArray().Select(r => $"{r[0].GetInt32()}..{r[1].GetInt32()}");
                Check.Equal(string.Join(" ", ranges), Show(match), $"ranges of \"{query}\" in \"{text}\"");
            }
            Check.That(matched >= 400, $"only {matched} matches compared");
        });

        suite.Add("fuzzy: the shared search scenario", () =>
        {
            using var file = JsonDocument.Parse(Check.File("Fixtures", "scenarios.json"));
            var scenario = file.RootElement.GetProperty("scenarios").EnumerateArray()
                .Single(s => s.GetProperty("id").GetString() == "fuzzy_search_and_history_export");
            var search = scenario.GetProperty("cases").EnumerateArray().Single(c => c.GetProperty("id").GetString() == "search");
            var query = search.GetProperty("query").GetString()!;
            var first = scenario.GetProperty("setup").GetProperty("history").EnumerateArray()
                .Select(e => e.GetString()!)
                .Where(text => FuzzySearch.Match(query, text) is not null)
                .MaxBy(text => FuzzySearch.Match(query, text)!.Score);
            Check.Equal(search.GetProperty("expect").GetProperty("first").GetString(), first);
            Check.Equal(search.GetProperty("expect").GetProperty("highlighted").GetString(), Highlighted(query, first!));
        });

        suite.Add("highlight: marks the matched ranges", () =>
        {
            var block = new TextBlock();
            SearchHighlight.SetMatch(block, FuzzySearch.Match("gh pr", "Open the GitHub PR now"));
            var ranges = block.TextHighlighters.Single().Ranges;
            Check.Equal("9+1 12+1 16+2", string.Join(" ", ranges.Select(r => $"{r.StartIndex}+{r.Length}")));
        });
        suite.Add("highlight: a recycled row loses the old marks", () =>
        {
            var block = new TextBlock();
            SearchHighlight.SetMatch(block, FuzzySearch.Match("a", "a"));
            SearchHighlight.SetMatch(block, FuzzySearch.Match("b", "a b"));
            Check.Equal(2, block.TextHighlighters.Single().Ranges.Single().StartIndex);
            SearchHighlight.SetMatch(block, null);
            Check.Equal(0, block.TextHighlighters.Count);
        });
    }
}
