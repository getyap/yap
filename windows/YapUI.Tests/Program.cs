using System.Diagnostics;
using YapUI.Tests;

// So that a client without a pipe name of its own never reaches a running Yap.
Environment.SetEnvironmentVariable("YAP_PIPE_NAME", $"yap-ui-tests-{Environment.ProcessId}");

var tests = new Suite();
FuzzySearchTests.Register(tests);
ModelTests.Register(tests);
IpcTests.Register(tests);
return await tests.RunAsync(filter: args.FirstOrDefault());

namespace YapUI.Tests
{
    public sealed class Suite
    {
        private static readonly TimeSpan Timeout = TimeSpan.FromSeconds(20);
        /// A lower count means that tests stopped being registered.
        private const int Minimum = 50;

        private readonly List<(string Name, Func<Task> Run)> _tests = [];

        public void Add(string name, Action run) => Add(name, () => { run(); return Task.CompletedTask; });

        public void Add(string name, Func<Task> run) => _tests.Add((name, run));

        public async Task<int> RunAsync(string? filter)
        {
            var clock = Stopwatch.StartNew();
            int passed = 0, failed = 0;
            foreach (var (name, run) in _tests)
            {
                if (filter is not null && !name.Contains(filter, StringComparison.OrdinalIgnoreCase)) continue;
                try
                {
                    await Task.Run(run).WaitAsync(Timeout);
                    passed++;
                    Console.WriteLine($"ok      {name}");
                }
                catch (Exception e)
                {
                    failed++;
                    Console.WriteLine($"FAILED  {name}\n        {e.GetType().Name}: {e.Message}\n{e.StackTrace}");
                }
            }
            bool enough = filter is not null ? passed + failed > 0 : _tests.Count >= Minimum;
            if (!enough) Console.WriteLine($"FAILED  only {passed + failed} tests ran");
            Console.WriteLine($"\n{passed} passed, {failed} failed in {clock.ElapsedMilliseconds} ms");
            return failed == 0 && enough ? 0 : 1;
        }
    }

    public static class Check
    {
        public static void That(bool condition, string message)
        {
            if (!condition) throw new InvalidOperationException(message);
        }

        public static void Equal<T>(T expected, T actual, string what = "value") =>
            That(EqualityComparer<T>.Default.Equals(expected, actual), $"{what}: expected <{expected}>, got <{actual}>");

        public static string File(params string[] path) =>
            System.IO.File.ReadAllText(Path.Combine([AppContext.BaseDirectory, .. path]));
    }
}
