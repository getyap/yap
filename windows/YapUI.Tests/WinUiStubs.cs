// The few WinUI types that the tested files mention, so that they compile without the Windows App
// SDK. They only store values; nothing here renders.

namespace Microsoft.UI
{
    public static class Colors
    {
        public static Windows.UI.Color Black => Windows.UI.Color.FromArgb(255, 0, 0, 0);
    }
}

namespace Windows.UI
{
    public readonly record struct Color(byte A, byte R, byte G, byte B)
    {
        public static Color FromArgb(byte a, byte r, byte g, byte b) => new(a, r, g, b);
    }
}

namespace Microsoft.UI.Xaml
{
    public enum Visibility { Visible, Collapsed }

    public readonly record struct Thickness(double Left, double Top, double Right, double Bottom);

    public class DataTemplate;

    public delegate void PropertyChangedCallback(DependencyObject target, DependencyPropertyChangedEventArgs e);

    public sealed class DependencyPropertyChangedEventArgs(object? newValue)
    {
        public object? NewValue { get; } = newValue;
    }

    public sealed class PropertyMetadata(object? defaultValue, PropertyChangedCallback changed)
    {
        public object? DefaultValue { get; } = defaultValue;
        public PropertyChangedCallback Changed { get; } = changed;
    }

    public sealed class DependencyProperty(PropertyMetadata metadata)
    {
        public PropertyMetadata Metadata { get; } = metadata;

        public static DependencyProperty RegisterAttached(
            string name, Type propertyType, Type ownerType, PropertyMetadata metadata) => new(metadata);
    }

    public class DependencyObject
    {
        private readonly Dictionary<DependencyProperty, object?> _values = [];

        public object? GetValue(DependencyProperty property) =>
            _values.GetValueOrDefault(property, property.Metadata.DefaultValue);

        public void SetValue(DependencyProperty property, object? value)
        {
            if (Equals(GetValue(property), value)) return;
            _values[property] = value;
            property.Metadata.Changed(this, new DependencyPropertyChangedEventArgs(value));
        }
    }
}

namespace Microsoft.UI.Xaml.Controls
{
    public sealed class TextBlock : DependencyObject
    {
        public List<Documents.TextHighlighter> TextHighlighters { get; } = [];
    }

    public abstract class DataTemplateSelector
    {
        protected abstract DataTemplate? SelectTemplateCore(object item);
        protected abstract DataTemplate? SelectTemplateCore(object item, DependencyObject container);
        public DataTemplate? SelectTemplate(object item) => SelectTemplateCore(item);
    }
}

namespace Microsoft.UI.Xaml.Documents
{
    public struct TextRange
    {
        public int StartIndex;
        public int Length;
    }

    public sealed class TextHighlighter
    {
        public Media.SolidColorBrush? Background { get; set; }
        public Media.SolidColorBrush? Foreground { get; set; }
        public List<TextRange> Ranges { get; } = [];
    }
}

namespace Microsoft.UI.Xaml.Media
{
    public sealed class SolidColorBrush(Windows.UI.Color color)
    {
        public Windows.UI.Color Color { get; } = color;
    }
}
