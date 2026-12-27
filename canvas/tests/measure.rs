//! The script that looks at a drawn page (`src/check/measure.js`), in a real
//! Chromium: what it finds, and as much what it leaves alone.
//!
//! Every page is in a frame of its own in one document, so that one browser
//! draws them all. Without a Chromium the test passes and says so, unless
//! `CANVAS_TEST_REQUIRE_CHROMIUM` is set, as in CI.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use iii_canvas::check::measured::script;
use serde_json::{Value, json};

/// A page, and what is said of it: `kind: some of its words` each, in any
/// order, `unsure: …` and `remark: …`.
struct Case {
    name: &'static str,
    size: (i32, i32),
    html: &'static str,
    said: &'static [&'static str],
}

const PHONE: (i32, i32) = (390, 844);

/// A font of this test: each letter is a box.
macro_rules! OWN_FONT {
    () => {
        "d09GMgABAAAAAAFMAAoAAAAAAygAAAEDAAEAAAAAAAAAAAAAAAAAAAAAAAAAAAAABmAAgVgKOEABNgIkAwYLBgAEIAVUByobdQIALgt4Q/WRD4Rgc2TjybVrTp3JVvFg64t4/vvDPPe9v6WlU+gDp1EDDGAzjtJOyJPxPbp54wk/nVSYtzEbYwNQDcBb/z8hB1Qb4D98YD281XT3Y8cRFWiIoQSBBhwQB2lhgAEuDruNDREUT1CNH13UOYWFQRjAGwemb5Ps6YchE6DQuMGCG8IvcGatLE2Sypb4ihnpHOln7Q0ggLVbLpCUQoGBwhpbwACRMXaLA/wuYRoE4fBzdvjwvHX9D3+RsnvuQI4VWoHQ8xbIicnMUQAA2S6CKENAAQBgeIIgGgFlpbWMjVja9qGcuXi/p+NWr4DAbRIr1U6D1IYULR/m2vcHAAA="
    };
}

const CASES: &[Case] = &[
    Case {
        name: "a screen with nothing wrong",
        size: PHONE,
        html: "<style>body{margin:0;font:16px/1.4 sans-serif;color:#111;background:#fff}main{padding:20px}
            button{width:100%;height:52px;border:0;border-radius:12px;background:#0a5;color:#fff;font:700 19px sans-serif}
            .row{display:flex;justify-content:space-between;padding:12px;border:1px solid #ddd}</style>
            <main><h1>Payment</h1><div class=row><span>Subtotal</span><b>$ 38.00</b></div>
            <p>Read <a href=terms.html>the terms</a> before you pay.</p><button>Pay $ 38.00</button></main>",
        said: &[],
    },
    // ---- the edges ----
    Case {
        name: "words past the right edge",
        size: PHONE,
        html: "<body style='margin:20px'><p style='white-space:nowrap'>A line that nobody broke and that goes on and on past the edge of the phone",
        said: &["overflow: points past the right edge"],
    },
    Case {
        name: "a picture wider than the phone",
        size: PHONE,
        html: "<p>Mug</p><img width=600 height=200 alt=Mug src='data:image/gif;base64,R0lGODlhAQABAAAAACwAAAAAAQABAAA='>",
        said: &["overflow: this img goes"],
    },
    Case {
        name: "a row that is swiped, with the next card peeking",
        size: PHONE,
        html: "<style>.r{display:flex;gap:12px;overflow-x:auto}.c{flex:0 0 260px;height:120px}</style>
            <div class=r><div class=c>First card of three</div><div class=c>Second card of three</div><div class=c>Third card</div></div>",
        said: &[],
    },
    Case {
        name: "a menu parked outside, and words for a screen reader",
        size: PHONE,
        html: "<style>nav{position:fixed;top:0;left:-300px;width:280px}
            .sr{position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0,0,0,0);white-space:nowrap}
            .far{position:absolute;left:-9999px}</style>
            <nav>Menu of the shop</nav><p>Shop</p><span class=sr>Skip to the content</span><span class=far>Hidden</span>",
        said: &[],
    },
    Case {
        name: "a page longer than its screen",
        size: PHONE,
        html: "<body style='margin:0'><div style='height:900px'></div><p>Total to pay</p>",
        said: &["remark: the page goes on below to 9"],
    },
    Case {
        name: "a last row cut in half by a screen that hides the rest",
        size: (390, 300),
        html: "<style>body{margin:0;height:300px;overflow:hidden}main{height:300px;overflow:hidden}p{margin:0;height:86px;font:40px/86px sans-serif}</style>
            <main><p>Bread</p><p>Milk</p><p>Honey</p><p>Coffee</p><p>Sugar</p></main>",
        said: &["remark: doesn't scroll when somebody plays it"],
    },
    Case {
        name: "the same row in a list that scrolls",
        size: (390, 300),
        html: "<style>body{margin:0;height:300px;overflow:hidden}main{height:300px;overflow-y:auto}p{margin:0;height:86px;font:40px/86px sans-serif}</style>
            <main><p>Bread</p><p>Milk</p><p>Honey</p><p>Coffee</p><p>Sugar</p></main>",
        said: &[],
    },
    Case {
        name: "a last button whose words are inside the screen and whose box isn't",
        size: PHONE,
        html: "<style>body{margin:0}main{height:816px}a{display:block;height:52px;background:#024;color:#fff;text-align:center;font:17px/28px sans-serif}</style>
            <main>Repairs</main><a href=#>Bring it</a>",
        said: &["remark: \"Bring it\" (a) is cut where the screen ends: 24 of its 52 points are below"],
    },
    Case {
        name: "the same button in a screen that hides the rest",
        size: PHONE,
        html: "<style>body{margin:0}section{height:844px;overflow:hidden}main{height:816px}a{display:block;height:52px;background:#024;color:#fff;text-align:center;font:17px/28px sans-serif}</style>
            <section><main>Repairs</main><a href=#>Bring it</a></section>",
        said: &["remark: section is cut where the screen ends, at \"Bring it\""],
    },
    Case {
        name: "the same button in a list that scrolls, and one that ends with the screen",
        size: PHONE,
        html: "<style>body{margin:0}section{height:792px;overflow-y:auto}main{height:764px}a{display:block;height:52px;background:#024;color:#fff;text-align:center;font:17px/52px sans-serif}</style>
            <section><main>Repairs</main><a href=#>Bring it</a></section><a href=#>Ask</a>",
        said: &[],
    },
    Case {
        name: "buttons whose boxes go past the sides, and whose words don't",
        size: PHONE,
        html: "<style>body{margin:0}a{display:block;height:52px;width:200px;margin:20px 0;background:#024;color:#fff;font:17px/52px sans-serif}</style>
            <p>Repairs</p><a href=# style='margin-left:260px'>Bring it</a><a href=# class=ask style='margin-left:-40px;text-align:right'>Ask first</a>",
        said: &[
            "overflow: \"Bring it\" goes 70 points past the right edge",
            "overflow: \"Ask first\" goes 40 points past the left edge",
        ],
    },
    Case {
        name: "links in a text, and a row as wide as the screen and more",
        size: PHONE,
        html: "<style>body{margin:0}main{height:820px}.row{display:block;margin:0 -12px;height:52px;background:#eef;color:#024;font:17px/52px sans-serif;padding-left:32px}</style>
            <main><a class=row href=#>Flat tyre</a></main><p style='margin:0;font:16px/22px sans-serif'>Read <a href=#>the terms</a> before you pay",
        said: &[],
    },
    Case {
        name: "a button whose words are stuck to its top",
        size: PHONE,
        html: "<style>a{display:block;width:200px;height:56px;margin:20px;background:#024;color:#fff;text-align:center;font:17px sans-serif}</style>
            <a href=#>Give back</a><a href=#>Lend</a>",
        said: &["remark: points above the middle of its button"],
    },
    Case {
        name: "buttons whose words are in the middle, or are there for a reason",
        size: PHONE,
        html: "<style>.b{display:flex;align-items:center;justify-content:center;width:200px;height:56px;margin:20px;background:#024;color:#fff;border:0;font:17px sans-serif}
            .day{display:block;box-sizing:border-box;width:52px;height:60px;padding:6px;border:1px solid #999;color:#111;text-align:left}
            .dot{display:block;width:52px;height:60px;padding-top:6px;box-sizing:border-box;background:#eee;color:#111;text-align:center}
            .dot i{display:block;width:8px;height:8px;margin:12px auto 0;border-radius:4px;background:#a00}
            .bar{position:fixed;bottom:0;left:0;right:0;height:84px;padding-top:16px;box-sizing:border-box;background:#0a5;color:#fff;text-align:center;border:0;font:700 19px sans-serif}
            body{margin:0;height:844px}</style>
            <a class=b href=#>Give back</a><button class=b>Lend</button><a class=day href=#>12</a><a class=dot href=#>13<i></i></a>
            <p style='margin-top:300px'>Loans</p><a class=bar href=#>New loan</a>",
        said: &[],
    },
    Case {
        name: "a list that scrolls in its own box",
        size: (390, 300),
        html: "<body style='margin:0'><div style='height:300px;overflow-y:auto'><p style='margin:0;height:140px'>One</p>
            <p style='margin:0;height:155px'>Two</p><p style='margin:0;height:200px'>Three</p></div>",
        said: &[],
    },
    Case {
        name: "a blurred shape that hangs over the edge",
        size: PHONE,
        html: "<style>i{position:absolute;right:-80px;bottom:-90px;width:300px;height:300px;border-radius:50%;background:#cdf;filter:blur(40px)}
            body{overflow:hidden;height:844px;margin:0}</style><i></i><h1>Welcome</h1>",
        said: &[],
    },
    // ---- cut words ----
    Case {
        name: "a title cut by its box",
        size: PHONE,
        html: "<div style='width:160px;overflow:hidden;white-space:nowrap;font-size:18px'>Checkout in one single page",
        said: &["cut_text: is cut at its side"],
    },
    Case {
        name: "an ellipsis on purpose, and a clamp",
        size: PHONE,
        html: "<div style='width:160px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis'>Checkout in one single page</div>
            <div style='width:160px;overflow:hidden;display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical'>One two three four five six seven eight nine ten eleven twelve thirteen</div>",
        said: &[],
    },
    Case {
        name: "an ellipsis that does nothing: the words are in a row of boxes",
        size: PHONE,
        html: "<div style='display:flex;width:160px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis'>Checkout in one single page</div>",
        said: &["cut_text: is cut at its side"],
    },
    Case {
        name: "a paragraph with no room for its last lines",
        size: PHONE,
        html: "<div style='width:200px;height:50px;overflow:hidden;font:16px/20px sans-serif'>One two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen",
        said: &["cut_text: is cut at the bottom"],
    },
    Case {
        name: "a tight line isn't cut, nor what fades out, nor a closed panel",
        size: PHONE,
        html: "<div style='overflow:hidden;font:700 40px/1 sans-serif'>Agpqy</div>
            <div style='width:200px;height:44px;overflow:hidden;-webkit-mask-image:linear-gradient(#000,transparent);mask-image:linear-gradient(#000,transparent)'>One two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen</div>
            <div style='height:0;overflow:hidden'>What is in the closed panel</div>",
        said: &[],
    },
    Case {
        name: "words that spill out of a button, and a badge that sticks out of its card",
        size: PHONE,
        html: "<style>.b{width:90px;height:48px;background:#024;color:#fff;white-space:nowrap}
            .c{position:relative;width:200px;height:80px;background:#eee;margin:30px}.n{position:absolute;top:-12px;right:-20px}</style>
            <div class=b>Finish the order now</div><div class=c>Cart<span class=n>12 new</span></div>",
        said: &["overflow: out of its own box"],
    },
    Case {
        name: "something fixed isn't cut by the box it is written in",
        size: PHONE,
        html: "<div style='width:50px;height:20px;overflow:hidden'><p style='position:fixed;top:100px;left:20px;margin:0'>A notice about the order</p></div>",
        said: &[],
    },
    // ---- one over the other ----
    Case {
        name: "words over words",
        size: PHONE,
        html: "<style>.c{position:relative;height:500px}.c b{position:absolute;top:4px;left:60px}</style><div class=c>Total to pay<b>$ 38.00</b></div>
            <svg width=300 height=60><text x=10 y=30>12 March</text><text x=40 y=32>13 March</text></svg>",
        said: &[
            "text_over_text: \"Total to pay\" and \"$ 38.00\" are one over the other",
            "text_over_text: \"12 March\" and \"13 March\"",
        ],
    },
    Case {
        name: "words close to words, on a card over them, turned, or for the eye alone",
        size: PHONE,
        html: "<style>*{margin:0}h1{font:700 40px/.85 sans-serif}.c{position:relative;height:500px}.d{position:absolute;top:0;left:20px;background:#fff;padding:8px}
            .t{position:absolute;top:200px;left:40px;transform:rotate(-30deg)}.w{position:absolute;top:0;left:0;font-size:90px;opacity:.08}</style>
            <h1>A tide for<br>every boat</h1><p>Harbour <sup>2</sup><i style='margin-left:-3px'>now</i></p>
            <div class=c>Under the card there are words<div class=d>On the card there are more</div><p style='margin-top:180px'>A long line of words that goes under the stamp</p>
            <span class=t>Paid in full</span><span class=w aria-hidden=true>38</span></div>",
        said: &["low_contrast: \"38\""],
    },
    Case {
        name: "a button somebody can't reach",
        size: PHONE,
        html: "<style>.c{position:relative;height:500px}button{width:200px;height:48px;border:0}.o{position:absolute;top:0;left:0;width:260px;height:60px;background:#eee}</style>
            <div class=c><button>Pay now</button><div class=o>Your cart was saved</div></div>",
        said: &["covered: \"Pay now\" can't be pressed: div.o is over it"],
    },
    Case {
        name: "a menu open over buttons, a corner over one, and one that lets the press through",
        size: PHONE,
        html: "<style>*{box-sizing:border-box}.c{position:relative;height:500px}button{display:block;width:300px;height:48px;border:0;margin-bottom:10px}
            .m{position:absolute;top:110px;left:0;width:180px;height:180px;background:#fff}.n{position:absolute;top:0;left:270px;width:44px;height:30px;background:#fdd}
            .p{position:absolute;top:58px;left:0;width:300px;height:48px;background:rgba(0,0,0,.05);pointer-events:none}</style>
            <div class=c><button>First of all</button><button>The second</button><button>The third</button><div class=n>New</div><div class=p></div>
            <div class=m><button>Rename</button><button>Delete</button></div></div>",
        said: &["unsure: \"The third\", under div.m: fine if that opens over it"],
    },
    // ---- room ----
    Case {
        name: "a lower half with nothing but the tabs of every screen",
        size: PHONE,
        html: "<style>body{margin:0;min-height:844px;background:#fafafa}nav{position:absolute;bottom:0;width:100%;height:60px;display:flex}nav a{flex:1;display:block;height:60px}</style>
            <h1>Orders</h1><p>Two of them</p><nav><a href=a.html>Home</a><a href=b.html>Orders</a></nav>",
        said: &["remark: % of the screen is empty: the last thing ends at"],
    },
    Case {
        name: "a lower half with a button where the thumb is",
        size: PHONE,
        html: "<style>body{margin:0;height:844px;position:relative}button{position:absolute;bottom:20px;left:20px;width:350px;height:52px}</style><h1>Payment</h1><button>Pay</button>",
        said: &[],
    },
    Case {
        name: "words that a zoom takes past the right edge, and a button it makes large enough",
        size: PHONE,
        html: "<style>body{margin:0}div{zoom:2}p{width:190px;margin:0;white-space:nowrap;font:14px sans-serif}button{width:30px;height:24px;border:0}</style>
            <div><p>Bring your bike to the shop today</p><button>Ask</button></div>",
        said: &["overflow: points past the right edge"],
    },
    // ---- letters ----
    Case {
        name: "letters the page doesn't bring, and a field that forgot the page's",
        size: PHONE,
        html: concat!("<style>@font-face{font-family:Own;src:url(data:font/woff2;base64,", OWN_FONT!(), ")}
            @font-face{font-family:Broken;src:url(data:font/woff2;base64,AAAA)}
            body{font:17px Own,sans-serif}.b{font-family:broken}</style>
            <h1 style='font-family:\"Inter\",system-ui'>Repairs</h1><p class=a style='font-family:Inter'>Flat tyre</p>
            <p class=b>Gears</p><p>Brakes <b>from 20</b></p><input value=Name style='height:44px;font-size:17px'>"),
        said: &[
            "remark: letters the page doesn't bring: \"Inter\", 2 texts (h1, p.a); \"broken\", 1 text (p.b); \"Arial\", 1 text (input).",
        ],
    },
    Case {
        name: "letters the page brings, by a name written in other letters",
        size: PHONE,
        html: concat!("<style>@font-face{font-family:'Own Face';src:url(data:font/woff2;base64,", OWN_FONT!(), ")}
            body{font:17px 'own face',sans-serif}input{font:inherit;height:44px}</style>
            <h1>Repairs</h1><p>Flat tyre</p><p style='font-family:system-ui'>\u{2192}</p><input value=Name>"),
        said: &[],
    },
    Case {
        name: "small letters are told once a kind",
        size: PHONE,
        html: "<style>small{font-size:9px;display:block}</style><small>8 % included</small><small>Ships today</small><small>·</small>
            <p>H<sub style='font-size:9px'>2</sub>O</p>",
        said: &["small_text: \"8 % included\" is 9 points: 11 is the least (1 more of its kind)"],
    },
    Case {
        name: "letters made smaller or larger by a scale",
        size: PHONE,
        html: "<div style='transform:scale(.5);transform-origin:0 0'><p>Half of sixteen</p></div>
            <div style='zoom:2'><p style='font-size:7px'>Twice seven</p></div>",
        said: &["small_text: is 8 points"],
    },
    Case {
        name: "the letters of a chart",
        size: PHONE,
        html: "<svg viewBox='0 0 780 400' width=390 height=200><rect width=780 height=400 fill='#fff'/><text x=20 y=60 font-size=16>Sales in March</text>
            <text x=20 y=160 font-size=30 fill='#ccc'>Too pale</text></svg>",
        said: &["small_text: \"Sales in March\" is 8 points", "low_contrast: \"Too pale\""],
    },
    // ---- colours ----
    Case {
        name: "grey on white",
        size: PHONE,
        html: "<p style='color:#999'>Optional</p><p style='color:#999;font-size:25px'>Large grey</p><p style='color:#777;font-size:24px'>Large enough</p>",
        said: &[
            "low_contrast: \"Optional\" is 2.8 to 1 against what is behind it (#999999 on #ffffff): 4.5",
            "low_contrast: \"Large grey\" is 2.8 to 1 against what is behind it (#999999 on #ffffff): 3 ",
        ],
    },
    Case {
        name: "colours seen through others",
        size: PHONE,
        html: "<div style='background:#000'><div style='background:rgba(255,255,255,.1)'><p style='color:rgba(255,255,255,.4);margin:0'>Faint</p>
            <p style='color:#fff;margin:0'>Clear</p><p style='color:#fff;opacity:.3;margin:0'>Faded</p></div></div>",
        said: &["low_contrast: \"Faint\"", "low_contrast: \"Faded\""],
    },
    Case {
        name: "a bar hides what a scroll would show, and a sheet hides the page on purpose",
        size: PHONE,
        html: "<style>p{height:60px;margin:0}i{position:fixed;left:0;right:0;bottom:0;background:#fff;font-style:normal}</style>
            <div style='height:740px'>Tide</div><p>Tell Leo</p><p>Ring twice</p><i style='height:120px'>Hear it ring</i>",
        said: &["unsure: \"Tell Leo\" and 1 more, under a bar that stays"],
    },
    Case {
        name: "a sheet over the page",
        size: PHONE,
        html: "<style>i{position:fixed;left:0;right:0;bottom:0;background:#fff;font-style:normal}</style>
            <div style='height:740px'>Tide</div><p>Tell Leo</p><i style='height:500px'>Which harbour?</i>",
        said: &[],
    },
    Case {
        name: "over a picture nobody can say, over a gradient sometimes",
        size: PHONE,
        html: "<style>div{height:60px;color:#fff}</style>
            <div style='background:url(data:image/gif;base64,R0lGODlhAQABAAAAACwAAAAAAQABAAA=)'>On a picture</div>
            <div style='background:linear-gradient(#000,#fff)'>Half and half</div><div style='background:linear-gradient(#fff,#eee)'>White on white</div>
            <div style='background:linear-gradient(#000,#222)'>All dark</div>",
        said: &[
            "unsure: \"On a picture\", over a picture",
            "unsure: \"Half and half\", over a gradient",
            "low_contrast: \"White on white\"",
        ],
    },
    Case {
        name: "what is behind is what is drawn there, not what it is written in",
        size: PHONE,
        html: "<style>.h{position:relative;height:200px;background:#fff}.h i{position:absolute;inset:0;background:#123;pointer-events:none}
            .h p{position:relative;color:#fff}</style><div class=h><i></i><p>Over the dark one</p></div>",
        said: &[],
    },
    Case {
        name: "behind a dialog nothing is judged, and what can't be used may be pale",
        size: PHONE,
        html: "<style>.v{position:fixed;inset:0;background:rgba(0,0,0,.5);pointer-events:none}.d{position:fixed;top:300px;left:40px;width:300px;height:160px;background:#fff}</style>
            <p style='color:#888'>Behind</p><div class=v></div><div class=d><p>Delete it?</p><button disabled style='height:48px;width:200px;color:#ccc;background:#eee'>Delete</button></div>",
        said: &[],
    },
    Case {
        name: "colours of now",
        size: PHONE,
        html: "<p style='color:oklch(0.85 0.05 250)'>Pale blue</p><p style='color:color(display-p3 0 0 .5)'>Deep blue</p>",
        said: &["low_contrast: \"Pale blue\""],
    },
    Case {
        name: "a word made of a gradient",
        size: PHONE,
        html: "<h1 style='background:linear-gradient(#f0f,#00f);-webkit-background-clip:text;-webkit-text-fill-color:transparent'>Bright</h1>",
        said: &["unsure: \"Bright\", whose colours are blended"],
    },
    // ---- to press ----
    Case {
        name: "things too small to press",
        size: PHONE,
        html: "<style>body{margin:40px}.x{width:24px;height:24px;border:0;padding:0;display:block;margin:30px}</style>
            <button class=x aria-label=Close></button><button class=x aria-label=Share></button>
            <a href=a.html style='display:block;width:200px'>Forgot the password?</a>",
        said: &[
            "small_target: \"Close\" is 24 by 24 points to press: 44 by 44 is the least here (1 more like it)",
            "small_target: \"Forgot the password?\" is 200 by",
        ],
    },
    Case {
        name: "an area larger than what is drawn, and a label that counts",
        size: PHONE,
        html: "<style>body{margin:60px}.x{position:relative;width:24px;height:24px;border:0;padding:0;display:block}.x::after{content:'';position:absolute;inset:-12px}
            label{display:flex;align-items:center;height:48px;margin-top:40px}</style>
            <button class=x aria-label=Close></button><label><input type=checkbox> Remember this card</label>",
        said: &[],
    },
    Case {
        name: "the same button on a computer",
        size: (1_440, 900),
        html: "<body style='margin:40px'><button style='width:90px;height:34px'>Save</button><p><button style='width:90px;height:24px'>Undo</button>",
        said: &["small_target: \"Undo\" is 90 by 24 points to press: 32 by 32"],
    },
    // ---- the rest ----
    Case {
        name: "a page that draws nothing",
        size: PHONE,
        html: "<div id=root></div><script>document.getElementById('nobody')</script>",
        said: &["trouble: shows nothing"],
    },
    Case {
        name: "a page that hides what is asked of it",
        size: PHONE,
        html: "<img name=body><img name=querySelectorAll><form><input name=id><input name=getBoundingClientRect value=x style='height:50px'><input name=parentElement style='height:50px'>
            <p style='color:#ccc'>Pale</p></form>",
        said: &["low_contrast: \"Pale\"", "small_target: this input"],
    },
];

fn chromium() -> Option<PathBuf> {
    let named = std::env::var_os("CANVAS_TEST_CHROMIUM").map(PathBuf::from);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let installed = std::env::split_paths(&path).flat_map(|folder| {
        ["google-chrome", "google-chrome-stable", "chromium"].map(|name| folder.join(name))
    });
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let mut playwright: Vec<PathBuf> = std::fs::read_dir(home.join(".cache/ms-playwright"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    // The newest first. The one without a window opens the soonest.
    playwright.sort();
    playwright.reverse();
    let shell = "chrome-headless-shell-linux64/chrome-headless-shell";
    let shells = playwright.iter().map(|folder| folder.join(shell));
    let whole = playwright
        .iter()
        .map(|folder| folder.join("chrome-linux64/chrome"));
    let mut all = named
        .into_iter()
        .chain(shells)
        .chain(installed)
        .chain(whole);
    let found = all.find(|path| path.is_file());
    let must =
        std::env::var_os("CANVAS_TEST_REQUIRE_CHROMIUM").is_some_and(|value| !value.is_empty());
    assert!(
        found.is_some() || !must,
        "CANVAS_TEST_REQUIRE_CHROMIUM is set and there is no Chromium"
    );
    found
}

/// Answers one connection: the page, or, when it is what the page sends
/// back, that.
fn converse(mut stream: TcpStream, page: &str) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).ok()?;
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let length = head.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("content-length")
            .then(|| value.trim().parse().ok())?
    });
    if head.starts_with("POST ") {
        let mut body = vec![0; length?];
        stream.read_exact(&mut body).ok()?;
        return Some(body);
    }
    let answer = if head.starts_with("GET / ") { page } else { "" };
    let size = answer.len();
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {size}\r\nconnection: close\r\n\r\n{answer}"
    );
    None
}

/// What the script says of each page.
fn measure(pages: &[Value]) -> Option<Vec<Value>> {
    let Some(chromium) = chromium() else {
        eprintln!("skipped: no Chromium here");
        return None;
    };
    let folder = tempfile::tempdir().unwrap();
    // `</script>` in a page would end this one's.
    let data = |value: Value| value.to_string().replace("</", "<\\/");
    let page = format!(
        "<!doctype html><script>
        const pages = {};
        onload = async () => {{
          const all = []
          for (const page of pages) {{
            const frame = document.createElement('iframe')
            frame.style.cssText = `border:0;width:${{page.w}}px;height:${{page.h}}px`
            frame.srcdoc = page.html
            await new Promise((done) => {{ frame.onload = done; document.body.append(frame) }})
            try {{
              all.push(frame.contentWindow.eval(page.script))
            }} catch (error) {{ all.push({{ failed: String(error.stack ?? error) }}) }}
            frame.remove()
          }}
          await fetch('/', {{ method: 'POST', body: JSON.stringify(all) }})
        }}
        </script>",
        data(json!(pages)),
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut browser = Command::new(chromium)
        .args([
            "--headless=new",
            "--no-sandbox",
            "--disable-gpu",
            "--hide-scrollbars",
            "--window-size=1600,1000",
            // One before 112 closes at once when it has nothing to do.
            "--remote-debugging-port=0",
        ])
        .args([
            "--no-first-run",
            "--no-proxy-server",
            "--disable-background-networking",
        ])
        .arg(format!(
            "--user-data-dir={}",
            folder.path().join("profile").display()
        ))
        .arg(format!("http://{}/", listener.local_addr().unwrap()))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("Chromium runs");
    let (send, answer) = std::sync::mpsc::channel();
    let page = Arc::new(page);
    std::thread::spawn(move || {
        // A browser opens connections before it has anything to ask.
        for stream in listener.incoming().flatten() {
            let (page, send) = (page.clone(), send.clone());
            std::thread::spawn(move || converse(stream, &page).map(|body| send.send(body)));
        }
    });
    let answer = answer.recv_timeout(Duration::from_secs(60));
    let _ = browser.kill();
    let _ = browser.wait();
    Some(serde_json::from_slice(&answer.expect("Chromium answers within a minute")).unwrap())
}

fn page(size: (i32, i32), html: &str, points: &[(f64, f64)]) -> Value {
    let (w, h) = (size.0.unsigned_abs(), size.1.unsigned_abs());
    json!({ "w": w, "h": h, "html": format!("<!doctype html>{html}"), "script": script(w, h, false, points) })
}

/// All that is said of a page, a line each, with its kind first.
fn said(answer: &Value) -> Vec<String> {
    let failed = answer["failed"].as_str();
    let mut said: Vec<String> = failed
        .map(|why| format!("failed: {why}"))
        .into_iter()
        .collect();
    for finding in answer["found"].as_array().into_iter().flatten() {
        said.push(format!(
            "{}: {}",
            finding["what"].as_str().unwrap(),
            finding["detail"].as_str().unwrap()
        ));
    }
    for (kind, name) in [
        ("missed", "missed"),
        ("unsure", "unsure"),
        ("remark", "remarks"),
    ] {
        for line in answer[name].as_array().into_iter().flatten() {
            said.push(format!("{kind}: {}", line.as_str().unwrap()));
        }
    }
    said
}

/// The browser is whichever the engine's machine has: each of these is one
/// that has something less. What it takes with it, and what is said of that.
#[test]
fn what_a_browser_doesnt_have_costs_only_its_own_check() {
    const FAULTS: &str = "<style>body{margin:0;font:16px sans-serif}p{margin:12px}</style>
        <p style='white-space:nowrap'>A line that nobody broke and that goes on and on past the edge of the phone</p>
        <p style='color:#ccc'>Pale</p><p style='font-size:9px'>Small</p><p style='height:12px;overflow:hidden'>Cut<br>off</p>
        <p style='visibility:hidden;color:#eee'>Hidden</p><p style='margin-top:-30px'>One</p><p style='margin-top:-30px'>Two</p>
        <button style='width:20px;height:20px;border:0'>x</button>";
    // `(what it lacks, the kinds that go, what is missed)`.
    let less: [(&str, &[&str], &[&str]); 9] = [
        ("", &[], &[]),
        // No global but in the newest ones: CI's has none.
        ("delete window.FontFaceSet", &[], &[]),
        ("delete Element.prototype.checkVisibility", &[], &[]),
        (
            "delete Document.prototype.fonts",
            &["remark: letters"],
            &["letters the page doesn't bring"],
        ),
        (
            "delete window.OffscreenCanvas",
            &["low_contrast", "text_over_text"],
            &["the contrast of the words", "words over words"],
        ),
        (
            "delete Document.prototype.elementsFromPoint",
            &["low_contrast", "text_over_text"],
            &[
                "the contrast of the words",
                "words over words",
                "what is under a point",
            ],
        ),
        (
            "delete Document.prototype.elementFromPoint",
            &["small_target"],
            &[
                "words under a bar that stays",
                "what lies over a button",
                "the size of what is pressed",
            ],
        ),
        (
            "delete window.CSSStyleSheet",
            &[],
            &["what lets a press through"],
        ),
        (
            "delete Range.prototype.getClientRects",
            &[
                "low_contrast",
                "text_over_text",
                "small_text",
                "cut_text",
                "overflow",
                "remark",
            ],
            &["the words of the page"],
        ),
    ];
    let pages = less.map(|(lacks, _, _)| {
        let html = format!("<script>{lacks}</script>{FAULTS}");
        page(PHONE, &html, &[(0.5, 0.1)])
    });
    // Nobody read its words: that isn't to say that it has none.
    let unread = "<script>delete Range.prototype.getClientRects</script><p>Hello</p>";
    let pages = [&pages[..], &[page(PHONE, unread, &[])]].concat();
    let Some(all) = measure(&pages) else {
        return;
    };
    let whole = said(&all[0]);
    let has = |kind: &str| whole.iter().any(|line| line.starts_with(kind));
    for kind in less.iter().flat_map(|(_, gone, _)| *gone) {
        assert!(has(kind), "{kind}: {whole:#?}");
    }
    for ((lacks, gone, missed), answer) in less.iter().zip(&all) {
        let mut left = whole.clone();
        left.retain(|line| !gone.iter().any(|kind| line.starts_with(kind)));
        let (told, rest): (Vec<_>, Vec<_>) = said(answer)
            .into_iter()
            .partition(|line| line.starts_with("missed: "));
        assert_eq!(rest, left, "{lacks}");
        let expected = missed
            .iter()
            .map(|what| format!("missed: {what}, which the engine's browser"));
        let all_told = expected
            .clone()
            .all(|line| told.iter().any(|told| told.starts_with(&line)));
        assert!(all_told && told.len() == missed.len(), "{lacks}: {told:#?}");
    }
    let unread = said(&all[less.len()]);
    assert!(
        unread.len() == 1 && unread[0].starts_with("missed: "),
        "{unread:#?}"
    );
}

#[test]
fn it_finds_what_is_wrong_and_leaves_the_rest_alone() {
    let pages: Vec<Value> = CASES
        .iter()
        .map(|case| page(case.size, case.html, &[]))
        .collect();
    let Some(all) = measure(&pages) else {
        return;
    };
    let mut wrong = Vec::new();
    for (case, answer) in CASES.iter().zip(&all) {
        let mut said = said(answer);
        // Most of these pages have a line or two, in the machine's letters.
        said.retain(|line| {
            (!line.contains("is empty") || case.name.starts_with("a lower half"))
                && (!line.contains("doesn't bring") || case.name.starts_with("letters the page"))
        });
        let mut rest = said.clone();
        let missing: Vec<&str> = case
            .said
            .iter()
            .filter(|expected| {
                let (kind, words) = expected.split_once(": ").unwrap();
                let is =
                    |line: &String| line.starts_with(&format!("{kind}: ")) && line.contains(words);
                match rest.iter().position(is) {
                    Some(at) => {
                        rest.remove(at);
                        false
                    }
                    None => true,
                }
            })
            .copied()
            .collect();
        if !missing.is_empty() || !rest.is_empty() {
            wrong.push(format!(
                "{}\n  missing {missing:?}\n  too much {rest:?}",
                case.name
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_point_leads_to_the_element_somebody_meant() {
    let html = "<style>body{margin:0;font:16px/20px sans-serif}*{margin:0}header{height:60px;background:#eee}li{height:50px;list-style:none}
        ul{padding:0}button{display:block;width:390px;height:60px;border:0}svg{display:block}.veil{position:fixed;inset:0;opacity:0;pointer-events:none}</style>
        <header><h1 class='title big'>Payment</h1></header>
        <ul><li><b>Pix</b></li><li>Card <span>ending 1234</span></li><li><b>Boleto</b></li></ul>
        <button id=pay><svg width=20 height=20><path d='M0 0h20v20H0z'/></svg></button>
        <img src='data:image/gif;base64,R0lGODlhAQABAAAAACwAAAAAAQABAAA=' width=390 height=100><i class=veil></i>";
    let points = [
        (30.0, 10.0),
        (10.0, 70.0),
        (10.0, 120.0),
        (200.0, 125.0),
        (2.0, 172.0),
        (200.0, 215.0),
        (50.0, 300.0),
        (200.0, 700.0),
        (5_000.0, -3.0),
    ]
    .map(|(x, y)| (x / 390.0, y / 844.0));
    let Some(all) = measure(&[page(PHONE, html, &points)]) else {
        return;
    };
    let under = all[0]["under"]
        .as_array()
        .unwrap_or_else(|| panic!("{}", all[0]));
    let selectors: Vec<_> = under
        .iter()
        .map(|it| it["selector"].as_str().unwrap_or("nothing"))
        .collect();
    assert_eq!(
        selectors,
        [
            "h1.title.big",
            "li:nth-of-type(1) > b",
            "li:nth-of-type(2)",
            "li:nth-of-type(2)",
            "li:nth-of-type(3) > b",
            "#pay",
            "img",
            "nothing",
            "h1.title.big",
        ]
    );
    assert_eq!(under[2]["text"], "Card ending 1234");
    assert_eq!(
        under[5]["place"],
        json!({ "x": 0, "y": 210, "w": 390, "h": 60 })
    );
    assert_eq!(
        under[6]["html"],
        "<img src=\"data:…\" width=\"390\" height=\"100\">"
    );
}
