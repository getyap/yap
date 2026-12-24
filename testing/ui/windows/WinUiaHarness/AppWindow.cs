using System.Text;
using System.Windows.Automation;

namespace WinUiaHarness;

/// A top-level window of another process, read through the UI Automation client.
public sealed class AppWindow(AutomationElement element)
{
    public AutomationElement Element { get; } = element;

    /// Finds an open window of `pid` that contains the control `id`.
    public static AppWindow? Find(int pid, string id) => AutomationElement.RootElement
        .FindAll(TreeScope.Children, new PropertyCondition(AutomationElement.ProcessIdProperty, pid))
        .Cast<AutomationElement>()
        .Select(window => new AppWindow(window))
        .FirstOrDefault(window => window.ById(id) is not null);

    public AutomationElement? ById(string id) => First(new PropertyCondition(AutomationElement.AutomationIdProperty, id));

    public AutomationElement? ByName(string name) => First(new PropertyCondition(AutomationElement.NameProperty, name));

    public AutomationElement? WaitById(string id, double seconds = 10) => Wait.For(() => ById(id), seconds);

    public AutomationElement Need(string id, double seconds = 10) =>
        WaitById(id, seconds) ?? throw new InvalidOperationException($"no control with AutomationId {id}");

    private AutomationElement? First(Condition condition)
    {
        if (Element.FindFirst(TreeScope.Descendants, condition) is { } found) return found;
        // WinUI 3 draws in child windows, and a client can miss them when walking down from the frame.
        foreach (var child in Native.ChildWindows(Element.Current.NativeWindowHandle))
        {
            try
            {
                if (AutomationElement.FromHandle(child).FindFirst(TreeScope.Subtree, condition) is { } inside) return inside;
            }
            catch (ElementNotAvailableException)
            {
            }
        }
        return null;
    }

    /// Names of the rows in a list, from top to bottom.
    public List<string> Rows(string listId) => ById(listId) is { } list
        ? list.FindAll(TreeScope.Descendants, new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.ListItem))
            .Cast<AutomationElement>().Select(row => row.Current.Name).ToList()
        : [];

    /// Activates a control the way assistive technology does. Returns the pattern that did it.
    public static string Activate(AutomationElement element)
    {
        if (element.TryGetCurrentPattern(SelectionItemPattern.Pattern, out var selection))
        {
            ((SelectionItemPattern)selection).Select();
            return nameof(SelectionItemPattern);
        }
        if (element.TryGetCurrentPattern(InvokePattern.Pattern, out var invoke))
        {
            ((InvokePattern)invoke).Invoke();
            return nameof(InvokePattern);
        }
        throw new InvalidOperationException($"{element.Current.AutomationId} has neither SelectionItemPattern nor InvokePattern");
    }

    /// Replaces the text of an edit control, or of the one inside a search box.
    public static string SetText(AutomationElement element, string text)
    {
        var edit = element.Current.ControlType == ControlType.Edit
            ? element
            : element.FindFirst(TreeScope.Descendants, new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.Edit)) ?? element;
        if (edit.TryGetCurrentPattern(ValuePattern.Pattern, out var value))
        {
            ((ValuePattern)value).SetValue(text);
            return nameof(ValuePattern);
        }
        edit.SetFocus();
        Native.Press(Keys.ControlKey, Keys.A);
        Native.Type(text);
        return "keyboard";
    }

    public static bool? IsOn(AutomationElement element) =>
        element.TryGetCurrentPattern(TogglePattern.Pattern, out var toggle)
            ? ((TogglePattern)toggle).Current.ToggleState == ToggleState.On
            : null;

    public static void Toggle(AutomationElement element) =>
        ((TogglePattern)element.GetCurrentPattern(TogglePattern.Pattern)).Toggle();

    public void Close() => ((WindowPattern)Element.GetCurrentPattern(WindowPattern.Pattern)).Close();

    /// The tree as text, for the log of a failed case.
    public string Describe(int limit = 150)
    {
        var text = new StringBuilder();
        int count = 0;
        void Visit(AutomationElement element, int depth)
        {
            if (count++ >= limit || depth > 14) return;
            var info = element.Current;
            text.AppendLine($"{new string(' ', depth * 2)}{info.ControlType?.ProgrammaticName} id={info.AutomationId} name={info.Name} class={info.ClassName}");
            for (var child = TreeWalker.ControlViewWalker.GetFirstChild(element); child is not null;
                 child = TreeWalker.ControlViewWalker.GetNextSibling(child))
                Visit(child, depth + 1);
        }
        Visit(Element, 0);
        return text.ToString();
    }
}
