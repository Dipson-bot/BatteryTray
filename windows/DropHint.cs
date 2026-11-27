using System.Drawing;

// Small label next to the cursor while a device is dragged off the taskbar strip: "Release to hide in the tray (^)".
sealed class DropHint : Form
{
    readonly Label label = new() { AutoSize = true, Padding = new Padding(10, 6, 10, 6) };

    public DropHint()
    {
        FormBorderStyle = FormBorderStyle.None;
        ShowInTaskbar = false;
        TopMost = true;
        StartPosition = FormStartPosition.Manual;
        AutoSize = true;
        AutoSizeMode = AutoSizeMode.GrowAndShrink;
        label.Font = new Font("Segoe UI Variable Text", 10f);
        Controls.Add(label);
    }

    protected override bool ShowWithoutActivation => true;
    protected override CreateParams CreateParams
    {
        get { var cp = base.CreateParams; cp.ExStyle |= 0x08000000 | 0x80 | 0x20; return cp; } // NOACTIVATE | TOOLWINDOW | TRANSPARENT
    }

    public void ShowAt(Point cursor, string text)
    {
        bool light = Strip.Light;
        BackColor = light ? Color.FromArgb(250, 250, 250) : Color.FromArgb(44, 44, 44);
        label.ForeColor = light ? Color.Black : Color.White;
        label.Text = text;
        Location = new Point(cursor.X + 14, cursor.Y - Height - 10);
        if (!Visible) Show();
    }
}
