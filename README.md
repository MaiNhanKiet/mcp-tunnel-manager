<div align="center">

<img src="https://cdn.jsdelivr.net/gh/MaiNhanKiet/mcp-tunnel-manager@main/src-tauri/icons/128x128@2x.png" width="128" alt="Chũi, chú chuột chũi đội mũ thợ mỏ, là biểu tượng của ứng dụng">

# MCP Tunnel Manager

**Đưa các MCP trên máy Windows của bạn tới ChatGPT, Claude và AI khác, qua đường hầm có khóa.**

Phiên bản 1.0.0 · Windows 10/11 x64 · [Tải bộ cài](https://github.com/MaiNhanKiet/mcp-tunnel-manager/releases/latest)

<img src="https://cdn.jsdelivr.net/gh/MaiNhanKiet/mcp-tunnel-manager@main/docs/images/tong-quan.png" width="860" alt="Trang Tổng quan khi Gateway và Tunnel đang chạy: bốn MCP kèm địa chỉ để sao chép">

</div>

## Ứng dụng làm gì?

MCP là những bộ công cụ mà AI có thể gọi, ví dụ để đọc file hoặc điều khiển Blender. Chúng thường chỉ chạy trong máy bạn, nên AI trên web không với tới được. MCP Tunnel Manager gom chúng vào một cổng, thêm bước xin phép, rồi mở đường ra Internet:

```text
MCP trên máy  →  Gateway  →  OAuth (bạn duyệt)  →  Tunnel (ngrok hoặc Cloudflare)  →  Ứng dụng AI
```

Bạn chỉ cần bấm hai nút, phần đào hầm để Chũi lo:

<div align="center">
<img src="https://cdn.jsdelivr.net/gh/MaiNhanKiet/mcp-tunnel-manager@main/docs/images/dao-ham.gif" width="816" alt="Hoạt hình: bấm Chạy Gateway rồi Mở Tunnel, Chũi chui xuống đất và đào tới Gateway, OAuth, Internet">
</div>

- **Nhiều MCP, một tên miền.** Mỗi MCP có địa chỉ riêng dạng `https://<domain>/<slug>/mcp`.
- **Tự cài công cụ còn thiếu**, không cần quyền Administrator.
- **Kho MCP** để tìm, cài và bảo trì MCP từ npm, PyPI hoặc file MCPB.
- **OAuth bật sẵn.** Ứng dụng AI phải được bạn cho phép mới vào được.
- **Giới hạn thư mục** cho từng MCP chạy bằng lệnh.
- **Giao diện sáng và tối**, kèm bảng điều khiển nhanh ở khay hệ thống.

## Cài đặt

1. Mở **[trang tải về](https://github.com/MaiNhanKiet/mcp-tunnel-manager/releases/latest)**, tải file có đuôi `_x64-setup.exe` ở mục **Assets**, rồi chạy file đó.
2. Windows SmartScreen có thể cảnh báo vì bộ cài chưa có chữ ký số. Chỉ chọn **More info → Run anyway** khi bạn tải file từ đúng trang trên.
3. Mở **MCP Tunnel Manager** từ Start Menu.

Khi lên phiên bản mới, hãy thoát hẳn ứng dụng rồi chạy bộ cài mới. Cấu hình nằm riêng ở `%APPDATA%\com.mcptunnel.manager`.

## Bắt đầu trong 5 bước

> Muốn được chỉ từng nút ngay trong ứng dụng? Bấm biểu tượng quyển sách ở góc dưới bên trái.

### 1. Cài công cụ

Mở **Công cụ** và bấm **Cài tất cả còn thiếu**. Ứng dụng sẽ cài Node.js, Supergateway và chương trình Tunnel bạn chọn.

<img src="https://cdn.jsdelivr.net/gh/MaiNhanKiet/mcp-tunnel-manager@main/docs/images/cong-cu.png" width="760" alt="Trang Công cụ liệt kê Node.js, Supergateway, ngrok và cloudflared">

### 2. Chọn đường ra Internet

Mở **Cài đặt → Tunnel & bảo mật** và chọn một trong hai:

| | ngrok | Cloudflare |
| --- | --- | --- |
| Hợp với | Người mới, muốn chạy nhanh | Người đã có tên miền trên Cloudflare |
| Cần có | [Authtoken](https://dashboard.ngrok.com/get-started/your-authtoken) | Tunnel Token và hostname |
| Domain | Không bắt buộc nhập | Bắt buộc |
| Việc phải làm thêm | Không | Tạo route HTTP tới `127.0.0.1:8001` trên Cloudflare Dashboard ([hướng dẫn](docs/chi-tiet-ky-thuat.md#cloudflare-tunnel)) |

<img src="https://cdn.jsdelivr.net/gh/MaiNhanKiet/mcp-tunnel-manager@main/docs/images/cai-dat.png" width="760" alt="Trang Cài đặt: chọn ngrok hoặc Cloudflare, bật OAuth, nhập Authtoken và domain">

### 3. Thêm MCP

Mở **MCP Servers**, bấm **Thêm MCP** để nhập tay hoặc **Tìm trong Kho** để cài gói có sẵn. Bấm **Kiểm tra** để chắc MCP chạy được, rồi gạt công tắc để bật.

<img src="https://cdn.jsdelivr.net/gh/MaiNhanKiet/mcp-tunnel-manager@main/docs/images/mcp-servers.png" width="760" alt="Trang MCP Servers: danh sách MCP, công tắc bật tắt và chi tiết của Filesystem">

Vài ví dụ để nhập tay:

| MCP | Kiểu | Lệnh hoặc URL | Tham số (mỗi dòng một tham số) |
| --- | --- | --- | --- |
| Filesystem | STDIO | `npx.cmd` | `-y`<br>`@modelcontextprotocol/server-filesystem`<br>`D:\Documents` |
| SolidCraft | STDIO | `solidcraft-cli` | `mcp`<br>`--connect`<br>`127.0.0.1:27878` |
| MCP chạy sẵn qua HTTP | HTTP | `http://127.0.0.1:9001/mcp` | |
| MCP chạy sẵn qua SSE | SSE | `http://127.0.0.1:9000/sse` | |

SolidCraft phải đang mở trên máy. Nếu Windows không tìm thấy `solidcraft-cli`, hãy nhập đường dẫn đầy đủ tới file đó.

### 4. Chạy Gateway và mở Tunnel

Về **Tổng quan**, bấm **Chạy Gateway**. Khi Gateway chạy xong, bấm **Mở Tunnel**, đọc cảnh báo rồi xác nhận **Tôi hiểu, mở Tunnel**.

### 5. Kết nối ứng dụng AI

1. Ở **Tổng quan**, bấm **Sao chép** bên cạnh MCP muốn dùng.
2. Trong ứng dụng AI, thêm một máy chủ MCP từ xa, dán địa chỉ vừa chép và chọn xác thực **OAuth**.
3. Trình duyệt sẽ mở một trang có mã 4 số. Chỉ bấm **Cho phép** khi mã đó trùng với mã trong MCP Tunnel Manager.

<div align="center">
<img src="https://cdn.jsdelivr.net/gh/MaiNhanKiet/mcp-tunnel-manager@main/docs/images/cho-phep-ai.png" width="400" alt="Hộp thoại Yêu cầu truy cập MCP từ ChatGPT, có mã 4 số và hai nút Từ chối, Cho phép">
</div>

**Cài đặt → Kết nối AI** có sẵn thông tin cần điền. Đây cũng là nơi thu hồi quyền của từng ứng dụng.

<img src="https://cdn.jsdelivr.net/gh/MaiNhanKiet/mcp-tunnel-manager@main/docs/images/ket-noi-ai.png" width="760" alt="Thẻ Kết nối ứng dụng AI và danh sách Phiên đã cấp quyền">

> Ứng dụng AI phải cho phép thêm MCP từ xa. Tính năng này có thể tùy gói tài khoản và cài đặt của nhà cung cấp.

## Các tính năng khác

### Kho MCP

Tìm, cài, cập nhật, quay lại phiên bản cũ và sao lưu MCP ở một nơi. Kho lấy dữ liệu từ danh mục công khai, nên hãy xem kỹ nguồn trước khi cài.

<img src="https://cdn.jsdelivr.net/gh/MaiNhanKiet/mcp-tunnel-manager@main/docs/images/kho-mcp.png" width="760" alt="Kho MCP, tab Đã cài, liệt kê sáu MCP">

### Điều khiển nhanh ở khay hệ thống

Bấm **X** chỉ ẩn cửa sổ, Gateway và Tunnel vẫn chạy. Nhấp chuột phải vào biểu tượng Chũi cạnh đồng hồ để chạy, dừng hoặc chép địa chỉ. Muốn tắt hẳn, chọn **Thoát hoàn toàn**.

<div align="center">
<img src="https://cdn.jsdelivr.net/gh/MaiNhanKiet/mcp-tunnel-manager@main/docs/images/khay-toi.png" width="280" alt="Bảng khay hệ thống giao diện tối khi hầm đã thông">
&nbsp;&nbsp;
<img src="https://cdn.jsdelivr.net/gh/MaiNhanKiet/mcp-tunnel-manager@main/docs/images/khay-sang.png" width="280" alt="Bảng khay hệ thống giao diện sáng khi Chũi đang ngủ">
</div>

### Giới hạn thư mục

Trong **MCP Servers**, mở một MCP kiểu STDIO rồi bấm **Thư mục** để chọn những thư mục AI được đụng tới. Mặc định là chỉ đọc.

<img src="https://cdn.jsdelivr.net/gh/MaiNhanKiet/mcp-tunnel-manager@main/docs/images/gioi-han-thu-muc.png" width="560" alt="Hộp thoại Giới hạn thư mục với hai thư mục được phép và tùy chọn Chỉ đọc">

- Khi bật giới hạn, MCP gốc được thay bằng bộ công cụ file có sẵn của ứng dụng. Bộ này chỉ đọc và ghi file văn bản UTF-8 tối đa 1 MiB, không mở được Word, Excel, PDF hay ảnh.
- Lưu xong, hãy kiểm tra và bật lại MCP, chạy Gateway, rồi làm mới danh sách công cụ trong ứng dụng AI.

### Sáng hoặc tối

Đổi bằng nút mặt trời hoặc mặt trăng ở góc dưới bên trái.

<img src="https://cdn.jsdelivr.net/gh/MaiNhanKiet/mcp-tunnel-manager@main/docs/images/tong-quan-sang.png" width="760" alt="Trang Tổng quan ở giao diện sáng">

## Dùng cho an toàn

- **Luôn bật OAuth.** Khi tắt, ai có địa chỉ cũng gọi được MCP của bạn.
- **Một lần cho phép áp dụng cho mọi MCP đang bật.** Hãy tắt những MCP không cần dùng.
- **Chọn thư mục nhỏ nhất đủ dùng.** Đừng chọn cả ổ đĩa hoặc nơi chứa mật khẩu.
- **Đọc kỹ từng lệnh Terminal trước khi duyệt.** Lệnh đã duyệt có thể tác động ra ngoài các thư mục bạn chọn.
- **Dừng Tunnel khi dùng xong.** Đừng chia sẻ token, file cấu hình hay nhật ký chưa xem lại.

## Khi gặp trục trặc

| Hiện tượng | Cách xử lý |
| --- | --- |
| Chưa chạy được Gateway | Mở **Công cụ** để cài phần còn thiếu, và bật ít nhất một MCP. |
| Không sửa được MCP | Gateway đang chạy. Bấm **Dừng để chỉnh sửa**. |
| MCP báo lỗi hoặc có 0 tools | Bấm **Kiểm tra** để xem lỗi. MCP kiểu HTTP cần chương trình của nó đang mở. |
| ngrok báo `ERR_NGROK_108` | Tài khoản đã đạt giới hạn phiên ngrok chạy cùng lúc. Tắt ngrok ở máy hoặc cửa sổ khác. |
| Cloudflare không mở được | Kiểm tra route phải trỏ tới cổng OAuth `8001`, không phải cổng Gateway `8000`. |
| AI không thấy công cụ mới | Làm mới MCP trong ứng dụng AI hoặc mở cuộc trò chuyện mới. |
| Cửa sổ biến mất | Ứng dụng đang ở khay hệ thống, cạnh đồng hồ. |

Vẫn chưa được? Mở **Nhật ký** để xem chi tiết.

## Dành cho người phát triển

Ứng dụng dùng Tauri 2 (Rust), React 19, TypeScript và Tailwind CSS v4.

**Cần cài trước:** [Node.js LTS](https://nodejs.org), [Rust stable MSVC](https://rustup.rs), [Visual Studio 2022 C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) kèm Windows SDK, và [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/).

```powershell
npm install
npm run desktop            # chạy thử, tự tải lại khi sửa mã
npm run package:windows    # tạo bộ cài .exe

cd src-tauri
cargo test --locked --lib  # chạy test phần Rust
```

Bộ cài nằm ở `src-tauri\target\release\bundle\nsis\`. Bạn cũng có thể nhấp đúp `Run-Windows.bat` để chạy thử hoặc `Build-Windows-EXE.bat` để tạo bộ cài.

```text
src/                     Giao diện React
src-tauri/src/           Phần Rust: tiến trình, OAuth, Tunnel, khay hệ thống
src-tauri/scripts/       Script cài công cụ
windows-quickstart/      Bản thử nhanh, mở bằng START-NOW.bat (không có OAuth)
examples/                Cấu hình MCP mẫu
docs/                    Tài liệu chi tiết và hình ảnh
```

**Khi tăng phiên bản**, sửa cùng một số ở `package.json`, `package-lock.json`, `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock` và `src-tauri/tauri.conf.json`. Giao diện tự lấy số này.

Cơ chế hoạt động, giới hạn của từng tính năng và cách chỉnh giao diện có trong **[Chi tiết kỹ thuật](docs/chi-tiet-ky-thuat.md)**.

---

<sub>Hình trong tài liệu chụp từ giao diện 1.0.0 với dữ liệu mẫu.</sub>
