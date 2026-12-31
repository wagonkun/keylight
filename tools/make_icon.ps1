# Draws KeyLight's logo and saves it as assets\keylight.ico.
# Run it with:  powershell -ExecutionPolicy Bypass -File tools\make_icon.ps1
# Add  -Preview picture.png  to see it large and small in one picture.
param([string]$Preview)
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System; using System.Drawing; using System.Drawing.Drawing2D; using System.Drawing.Text;
public static class Logo {
  static Color H(int c,int a=255){return Color.FromArgb(a,(c>>16)&255,(c>>8)&255,c&255);}
  static GraphicsPath R(float x,float y,float w,float h,float r){var p=new GraphicsPath();float d=2*r;
    p.AddArc(x,y,d,d,180,90);p.AddArc(x+w-d,y,d,d,270,90);p.AddArc(x+w-d,y+h-d,d,d,0,90);p.AddArc(x,y+h-d,d,d,90,90);p.CloseFigure();return p;}
  static void F(Graphics g,int c,float x,float y,float w,float h,float r,int a=255){using(var b=new SolidBrush(H(c,a)))using(var p=R(x,y,w,h,r))g.FillPath(b,p);}
  static void Grad(Graphics g,int top,int bottom,float x,float y,float w,float h,float r){using(var b=new LinearGradientBrush(new RectangleF(x,y-1,w,h+2),H(top),H(bottom),90f))using(var p=R(x,y,w,h,r))g.FillPath(b,p);}
  static void Halo(Graphics g,int c,float x,float y,float w,float h,float r,float spread,int strength){int n=40;for(int i=n;i>0;i--){float s=spread*i/n;double k=1.0-(double)i/n;F(g,c,x-s,y-s,w+2*s,h+2*s,r+s,Math.Max(1,(int)(strength*k*k*0.16)));}}
  static void Letter(Graphics g,string t,int c,float size,float cx,float cy){using(var ff=new FontFamily("Bahnschrift"))using(var p=new GraphicsPath()){p.FillMode=FillMode.Winding;p.AddString(t,ff,1,size,new PointF(0,0),StringFormat.GenericTypographic);var b=p.GetBounds();var m=new Matrix();m.Translate(cx-b.X-b.Width/2,cy-b.Y-b.Height/2);p.Transform(m);using(var br=new SolidBrush(H(c)))g.FillPath(br,p);}}
  // Everything is designed on a 256 x 256 grid.
  public static Bitmap Draw(int size){int big=1024;var B=new Bitmap(big,big);using(var g=Graphics.FromImage(B)){g.SmoothingMode=SmoothingMode.AntiAlias;g.ScaleTransform(4,4);
    // The light blue base that the key sits in.
    Grad(g,0xB4C2D6,0x93A4BC,8,8,240,240,56);using(var tile=R(8,8,240,240,56))g.SetClip(tile);
    bool small=size<=24; // tiny icons get a bigger key and letter, and no line
    float k=small?26:46, w=256-2*k, h=small?186:148;
    Halo(g,small?0x9DBBEA:0xD3E6FF,k+3,k+9,w-6,h+1,36,54,small?255:330);              // light from under the key
    F(g,0x7F8CA0,k,k+12,w,h+(small?4:8),38);                // front edge of the key
    Grad(g,0xFFFFFF,0xD3E2F8,k,k-4,w,h,38);                 // top of the key
    if(small){Letter(g,"K",0x23262D,180,128,k-4+h/2);}
    else{Letter(g,"K",0x23262D,112,128,k+58);F(g,0x8FB2E6,94,k+112,68,11,5.5f);}
    }
    var S=new Bitmap(size,size);using(var g=Graphics.FromImage(S)){g.InterpolationMode=InterpolationMode.HighQualityBicubic;g.PixelOffsetMode=PixelOffsetMode.HighQuality;g.DrawImage(B,new Rectangle(0,0,size,size),0,0,big,big,GraphicsUnit.Pixel);}B.Dispose();return S;}
  // The small sizes are stored as plain pixels (a "DIB"), and only the large ones as PNG.
  // Windows itself reads PNG at every size, but not every program does: Edge's list of
  // downloads showed a plain icon when the small ones were PNG too.
  static byte[] Pixels(Bitmap b){int n=b.Width;var m=new System.IO.MemoryStream();var o=new System.IO.BinaryWriter(m);
    o.Write(40);o.Write(n);o.Write(2*n);o.Write((short)1);o.Write((short)32);for(int i=0;i<6;i++)o.Write(0); // twice the height: picture + mask
    for(int y=n-1;y>=0;y--)for(int x=0;x<n;x++)o.Write(b.GetPixel(x,y).ToArgb());                           // from the bottom up
    o.Write(new byte[(n+31)/32*4*n]);return m.ToArray();}                                                   // an empty mask: the pixels know how see-through they are
  static byte[] Png(Bitmap b){var m=new System.IO.MemoryStream();b.Save(m,System.Drawing.Imaging.ImageFormat.Png);return m.ToArray();}
  // An .ico file is a small table of contents followed by one picture per size.
  public static void Save(string file){int[] sizes={16,20,24,32,40,48,64,128,256};
    using(var o=new System.IO.BinaryWriter(System.IO.File.Create(file))){o.Write((short)0);o.Write((short)1);o.Write((short)sizes.Length);int at=6+16*sizes.Length;var all=new System.Collections.Generic.List<byte[]>();
      foreach(int s in sizes){var d=s<=64?Pixels(Draw(s)):Png(Draw(s));all.Add(d);
        o.Write((byte)(s%256));o.Write((byte)(s%256));o.Write((short)0);o.Write((short)1);o.Write((short)32);o.Write(d.Length);o.Write(at);at+=d.Length;}
      foreach(var d in all)o.Write(d);}}
  public static void Sheet(string file){var b=new Bitmap(700,300);using(var g=Graphics.FromImage(b)){g.Clear(H(0x5B7A99));g.FillRectangle(new SolidBrush(H(0xF3F3F3)),280,0,210,300);g.FillRectangle(new SolidBrush(H(0x202020)),490,0,210,300);
    g.DrawImage(Draw(256),12,22,256,256);foreach(int x in new[]{300,510}){g.DrawImage(Draw(64),x,30,64,64);g.DrawImage(Draw(48),x+80,38,48,48);g.DrawImage(Draw(32),x,130,32,32);g.DrawImage(Draw(24),x+50,134,24,24);g.DrawImage(Draw(16),x+92,138,16,16);}}b.Save(file);}
}
'@
[Logo]::Save("$PSScriptRoot\..\assets\keylight.ico")
if($Preview){ [Logo]::Sheet($Preview) }
