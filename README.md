# MCP Tunnel Manager 1.0.0

## v0.2.1 — sửa lỗi build Rust trên Windows

Bản này sửa lỗi `future cannot be sent between threads safely` (Rust `MutexGuard` bị giữ qua `.await`) trong lệnh `install_tool` ở `src-tauri/src/lib.rs`.

**Cách chạy:** Giải nén project, mở PowerShell trong thư mục `mcp-tunnel-manager`, chạy `npm install` rồi `npm run desktop`. Máy cần Rust + Cargo + Microsoft C++ Build Tools + Windows SDK + WebView2 (như README bản v0.2.0).

**Giới hạn kiểm thử:** Chưa biên dịch trên Windows trong môi trường tạo file; sửa đổi tập trung vào đúng lỗi mà ảnh terminal thể hiện, nên nếu phát sinh lỗi build khác, cần xem thông báo mới.

---

# MCP Tunnel Manager — Windows Desktop

**Version 1.0.0**. Quản lý nhiều MCP local (STDIO / Streamable HTTP / SSE) qua **Supergateway 4.2+** và **ngrok**, không cố định vào SolidCraft hoặc port 8000.

## Giao diện mới v0.2.0

Bản React/Tauri đã dùng **Tailwind CSS v4 + shadcn/ui + Lucide React + font Nunito và Baloo 2** (bo tròn, đủ dấu tiếng Việt):

- Tailwind v4 tích hợp qua plugin `@tailwindcss/vite`, không dùng cấu hình Tailwind v3.
- shadcn/ui gồm các component được lưu trực tiếp tại `src/components/ui/` (Button, Badge, Input, Textarea, Switch, Dialog, Sonner, Card), có thể chỉnh sửa theo ý muốn; cấu hình CLI ở `components.json`.
- UI React/Tauri có **Dark/Light Mode** qua biểu tượng mặt trời / mặt trăng trên thanh trên. Giao diện nhớ trạng thái bằng localStorage.
- **Mascot Chũi** (chuột chũi đào hầm) nằm ở `src/components/mascot.tsx`, vẽ bằng SVG. Biểu cảm theo trạng thái Gateway/Tunnel; đèn mũ chỉ sáng khi Gateway chạy.
- Màu sắc sáng/tối khai báo một lần ở đầu `src/styles.css`; đổi biến ở đó là đổi toàn bộ giao diện.
- Font được tải bằng npm `@fontsource-variable/nunito` và `@fontsource-variable/baloo-2`; khi build Tauri, font nằm trong bundle và không phụ thuộc Google Fonts online.
- Trật tự layout và màu sắc đặc thù của Dashboard tiếp tục dùng CSS trong `src/styles.css` (hybrid migration); các control chính được thay bằng shadcn/ui + Tailwind.
- UI **QuickStart WinForms không phải UI React** nên không dùng Tailwind/shadcn. QuickStart ưu tiên Be Vietnam Pro nếu font đã cài trên Windows, không thì fallback Segoe UI. Dùng `Run-Windows.bat` để xem UI mới.

Trong ZIP có **hai cách chạy**:

1. **`START-NOW.bat`** — chạy ngay giao diện Windows native (WinForms / PowerShell 5.1), **không cần Node.js, Rust hoặc Visual Studio để mở giao diện**. Có thể cài Node, Supergateway, ngrok từ giao diện, rồi Start/Stop và lấy URL. **Dùng cách này trước nếu bạn muốn thử ngay.**
2. **`Run-Windows.bat`** — giao diện hiện đại Tauri 2 + React + TypeScript + Rust + Tailwind v4 + shadcn/ui trong chế độ development. Đây là mã nguồn sản phẩm sẽ build thành `.exe`; lần đầu phải có Node, Rust, C++ Build Tools và WebView2. Script kiểm tra Node/Rust và đề nghị cài bằng WinGet khi thiếu, đồng thời hướng dẫn cài C++ Build Tools.

**Không có `.exe` Tauri đã biên dịch sẵn trong ZIP**, vì môi trường tạo file không phải Windows và không có Rust toolchain/Windows SDK. Tuy nhiên, `START-NOW.bat` mở giao diện desktop ngay trên Windows 10/11 có Windows PowerShell 5.1 và .NET Framework (có sẵn trên hầu hết máy Windows). Không chạy script từ file ZIP chưa giải nén.

## Bắt đầu trong 1 phút (QuickStart)

1. Giải nén ZIP đến thư mục có quyền ghi, ví dụ `D:\MCP-Tunnel-Manager`.
2. Nhấp đúp `START-NOW.bat` (không cần chạy bằng Administrator).
3. Vào tab **Environment**, nhấn **BROWSE** để chọn thư mục, ví dụ `D:\MCP-Tools`, sau đó nhấn **SAVE**.
4. Nhấn **INSTALL ALL MISSING TOOLS**. Một cửa sổ PowerShell CLI mở lên để cài lần lượt **Node.js LTS → Supergateway → ngrok**. Chờ CLI kết thúc, sau đó nhấn **CHECK TOOLS**.
5. Vào **Cài đặt → ngrok**, nhập **Authtoken** rồi nhấn **Lưu Authtoken**. Lấy token ở https://dashboard.ngrok.com/get-started/your-authtoken.
6. Vào tab **MCP Servers**, chọn ví dụ SolidCraft để sửa và bật nó lên. Hoặc nhấn **NEW** để thêm MCP bất kỳ.
7. Vào **Dashboard**, nhấn **START GATEWAY**. Sau khi chạy, đánh dấu xác nhận rủi ro bảo mật rồi nhấn **START NGROK**. Nhấn **REFRESH** để nhận HTTPS URL.
8. URL MCP có dạng `https://<domain>.ngrok-free.app/<slug>/mcp`. Dùng URL trong cấu hình MCP/Apps của ChatGPT nếu loại kết nối và phương thức xác thực được tài khoản ChatGPT hỗ trợ.

Khi chạy Tauri (giao diện hiện đại), dùng `Run-Windows.bat`, vào **Công cụ**, chọn thư mục và nhấn **Cài tất cả còn thiếu**, rồi sang **MCP Servers** để bật hoặc thêm server.

## SolidCraft — thông số mẫu

- Name: `SolidCraft`
- Slug: `solidcraft`
- Kind: `STDIO`
- Command: `solidcraft-cli`
- Args (mỗi dòng một tham số):
  ```text
  mcp
  --connect
  127.0.0.1:27878
  ```

SolidCraft cần **đang chạy trên máy**, CLI `solidcraft-cli` phải có trong PATH và cổng `27878` phải có dịch vụ. Nếu CLI chỉ chạy trong thư mục khác, nhập đường dẫn tuyệt đối của chương trình.

Ví dụ MCP STDIO khác:

- Command: `npx.cmd`
- Args: `-y`, `@modelcontextprotocol/server-filesystem`, `D:\Documents` (mỗi tham số một dòng)
- **Cảnh báo:** MCP filesystem có thể đọc/sửa file trong thư mục được cấp; không nên đưa ra Internet khi chưa có xác thực.

Ví dụ HTTP MCP:

- Kind: `HTTP`
- Upstream URL: `http://127.0.0.1:9001/mcp`

## Cơ chế kỹ thuật

```text
MCP STDIO A ---\
MCP STDIO B ----> Supergateway 4.2+ -- 127.0.0.1:<gateway-port> -- ngrok HTTPS --> ChatGPT Web
MCP HTTP C  ---/              |             |                                      |
                               |             +-- /a/mcp                              |
                               |             +-- /b/mcp                              +-- /a/mcp
                               +-------------+-- /c/mcp                              +-- /b/mcp
```

- Tự tạo cấu hình `mcpServers` theo profile đang bật, mỗi server một endpoint `/<slug>/mcp`.
- Gateway bind ở `127.0.0.1` để không mở cổng mạng LAN. Chỉ ngrok đưa endpoint ra Internet khi người dùng cho phép.
- Ngrok lấy public base URL qua API cục bộ `http://127.0.0.1:4040/api/tunnels`. Khi một agent ngrok khác đã chiếm port 4040 hoặc đang có nhiều agent, cần tắt agent đó hoặc cấu hình lại: bản MVP chỉ đọc API 4040.
- `ngrok Authtoken` được lưu trong cấu hình ngrok của người dùng bằng `ngrok config add-authtoken`; giao diện không lưu token trong project.
- Node.js portable được tải từ `nodejs.org`, kiểm SHA256 theo `SHASUMS256.txt` trước khi cài. Supergateway cài bằng `npm install --prefix ... supergateway@^4.2.0`. ngrok lấy từ đường dẫn phân phối chính thức `bin.ngrok.com`.
- Tauri lưu profile tại thư mục `AppData` do Tauri quản lý. QuickStart dùng `%LOCALAPPDATA%\MCP-Tunnel-Manager\quickstart.json`. **Hai giao diện có kho profile riêng** trong MVP; nếu bạn dùng cả hai cần nhập MCP lại.
- Cập nhật profile yêu cầu dừng Gateway để tránh thay đổi kết nối giữa chừng.

## Quan trọng: an toàn & kết nối ChatGPT

**Đừng hiểu rằng có URL HTTPS là ChatGPT chắc chắn kết nối được.** Khả năng kết nối phụ thuộc việc ChatGPT tài khoản bạn cho phép custom MCP, transport, xác thực OAuth và các yêu cầu về bảo mật/khả năng truy cập.

**Phiên bản 0.2.0 chưa triển khai OAuth cho MCP công khai.** Tunnel mặc định tắt, phải xác nhận rủi ro trước khi bật. Nếu cấu hình ngrok đang để endpoint công khai không cần đăng nhập, ai có URL có thể gọi các MCP được bật. Không bật MCP có quyền điều khiển máy, truy cập dữ liệu riêng hoặc ghi file ở chế độ public không xác thực. Ưu tiên xác thực ở ngrok / reverse proxy / MCP provider theo đúng phương thức ChatGPT hỗ trợ.

Không chia sẻ file config chứa lệnh, token, biến môi trường, địa chỉ private. Luôn bật giới hạn quyền file của MCP nếu dùng filesystem.

## Build bản `.exe` Tauri

Windows 10/11 x64, cần:

- Node.js LTS + npm: https://nodejs.org
- Rust stable (MSVC): https://rustup.rs
- Visual Studio 2022 C++ Build Tools (Desktop development with C++ và Windows 10/11 SDK): https://visualstudio.microsoft.com/visual-cpp-build-tools/
- Microsoft Edge WebView2 Runtime: https://developer.microsoft.com/microsoft-edge/webview2/

Nếu các điều kiện trên đã sẵn sàng:

```powershell
npm install
npm run desktop
```

Để build installer:

```powershell
npm install
npm run package:windows
```

Hoặc nhấp đúp `Build-Windows-EXE.bat`. File sau build thường ở `src-tauri\target\release\bundle\nsis\`.

## Cấu trúc

```text
START-NOW.bat                # Native Windows GUI, mở được ngay
windows-quickstart/         # QuickStart WinForms và install-all
Run-Windows.bat              # Chạy Tauri dev
Build-Windows-EXE.bat       # Build Windows installer (NSIS)
windows-bootstrap.ps1       # Kiểm tra Node, Rust, Build Tools
src/                        # React + TypeScript + Tailwind CSS v4 + shadcn/ui + Nunito / Baloo 2
src-tauri/src/lib.rs         # Rust backend + process management
src-tauri/scripts/          # Portable dependency installer
src-tauri/tauri.conf.json   # Tauri v2 configuration
```

### Nguồn tham khảo kỹ thuật

- Tauri 2: https://v2.tauri.app/start/
- Supergateway (`--config` multi-server): https://github.com/supercorp-ai/supergateway
- ngrok agent/API: https://ngrok.com/docs/gateway/agent/api
- ngrok Windows download: https://ngrok.com/download/windows

### Giới hạn MVP

- 1 Gateway + 1 ngrok tunnel dùng chung cho nhiều MCP, thay vì tunnel riêng từng server.
- Chưa hỗ trợ OAuth, auto-start cùng Windows, proxy bearer token, nhập JSON hàng loạt hoặc cập nhật cấu hình nóng.
- UI QuickStart dùng PowerShell WinForms, UI Tauri dùng React. Không đồng bộ dữ liệu giữa hai UI.
- Chưa có bản Tauri `.exe` build và test trên Windows trong gói này; để kiểm tra các nút Start/Stop thực tế, thử `START-NOW.bat` trên Windows và xem tab Logs.

## Tự chỉnh giao diện

- `src/styles.css` — Tailwind v4 `@import`, màu theme CSS variables, phần layout dashboard hiện có.
- `src/components/ui/` — component shadcn/ui chỉnh trực tiếp: Button, Dialog, Switch, Input, Badge, Sonner, Card.
- `components.json` — cấu hình shadcn CLI. Thêm component mới: `npx shadcn@latest add tooltip select` sau `npm install`.
- `src/App.tsx` — giao diện ứng dụng, Dark/Light toggle, logic MCP.
- `src/main.tsx` — import Nunito và Baloo 2 từ Fontsource.

> **Giới hạn kiểm thử:** Công cụ tạo gói chạy trên Linux, không có Rust Windows toolchain và không truy cập được npm registry trong phiên tạo này. Vì vậy **chưa xác nhận `npm install`, `npm run build` hay `tauri build` thành công trên Windows**. Cấu trúc và cú pháp TSX đã được rà soát, nhưng nên chạy các lệnh trên Windows để kiểm tra thực tế và gửi log khi có lỗi.


## Kho MCP — Managed Package Center

- Mở **Kho MCP** trong sidebar để tìm từ Official MCP Registry, nhập tên package npm/PyPI hoặc chọn file MCPB/DXT.
- Import một cấu hình JSON hoặc lệnh `npx` / `uvx` đơn giản; URL HTTP/SSE và executable local được chuyển sang trình thêm profile thủ công.
- Wizard gồm Cấu hình → Xác nhận nguồn → Hoàn tất. Package được lưu tại thư mục AppData của Tauri, trong `managed-servers/<UUID>`; metadata trong `record.json`.
- npm được cài với `--save-exact --ignore-scripts`; Python dùng `uv venv` riêng và chỉ cài wheel. Có thể cài Node.js/uv còn thiếu từ wizard. Registry là danh mục công khai, không phải chứng nhận an toàn.
- File MCPB/DXT được kiểm tra đường dẫn ZIP, kích thước và link trước khi giải nén. Hỗ trợ manifest Windows đơn giản sử dụng Node, Python hoặc EXE trong bundle; chưa hỗ trợ `user_config` / `env`.
- Package mới có thể tạo profile tắt mặc định. Nếu Gateway đang chạy, vẫn có thể cài package nhưng cần dừng Gateway trước khi thêm profile. Không tự cấp quyền OAuth hoặc mở tunnel.
- Tab Đã cài cho phép kiểm tra MCP đã có profile, cài phiên bản khác song song và gỡ package không còn profile tham chiếu. Xóa profile trong MCP Servers trước khi gỡ package.
- Giới hạn: chưa hỗ trợ tự động clone/build GitHub, Docker pull, cài add-on ứng dụng đích, lưu secret hoặc thay thế/rollback profile tự động. Dùng cấu hình thủ công và tài liệu nhà phát hành khi cần.

### Tiếp nhận MCP có sẵn và kiểm tra Endpoint

- Kho MCP → Đã cài hiển thị cả package do ứng dụng cài và profile đã có từ trước (cài bên ngoài). Lọc theo nguồn; phát hiện runtime, file script và phiên bản NPM local khi có metadata đọc được, không chạy lệnh để đoán phiên bản.
- Tiếp nhận lưu ID profile trong `adopted-mcps.json` ở AppData, không đổi command/args, trạng thái, file gốc hay quyền sở hữu. Bỏ tiếp nhận chỉ xóa đánh dấu. Chưa tự migration, cập nhật hay gỡ package cài ngoài.
- Endpoint tự thực hiện initialize và tools/list một lần cho MCP đang bật khi Gateway sẵn sàng. Không tự khởi chạy MCP tắt hoặc MCP khi Gateway offline. Có tools và kết nối OK thì khóa nút; lỗi hoặc 0 tools có thể thử lại. Biểu tượng làm mới Endpoint xóa kết quả của MCP đang bật và kiểm tra lại nếu Gateway Online.

## Package Center - bảo trì MCP (cập nhật 13/12/2026)

Các mục dưới đây thay thế giới hạn MVP cũ về ENV và quản lý phiên bản.

- **Đã cài → Doctor:** kiểm tra runtime, entrypoint, metadata, engines Node/npm, các dependency NPM trực tiếp và một số công cụ phổ biến (Git, Docker, Ripgrep). Doctor không khởi chạy server, không tự cài phụ thuộc. Dùng **Kiểm tra** để xác nhận handshake. Chưa kiểm tra đầy đủ cây dependency transitive, wheel Python hoặc plugin của ứng dụng đích.
- **Repair:** mở trình cài lại chính xác phiên bản npm/PyPI hiện có vào thư mục riêng. Không ghi đè bản đang dùng. Sau khi cài thành công, vào bản đang gắn profile và chọn **Phiên bản / Rollback** để kiểm tra bản đích.
- **Update:** mở trình cài bản mới nhất hoặc phiên bản cụ thể; npm metadata sẽ được kiểm tra và cố định trước khi cài. Không tự chạy lifecycle scripts. Sau khi tải bản khác, chọn **Phiên bản / Rollback**.
- **Phiên bản / Rollback:** cần dừng Gateway/Tunnel. Chỉ chuyển sang bản cùng định danh package, cùng tham số, không đang gắn profile khác. Bản đích được chạy thử local với ENV hiện tại sau khi người dùng xác nhận. Chỉ chuyển khi initialize + tools/list thành công và không có lỗi được phát hiện; giữ nguyên slug, ID profile và ENV. Profile chuyển xong ở trạng thái tắt, người dùng kiểm tra và bật lại. Các bản cũ không bị xóa tự động. Profile đã sửa lệnh/tham số ngoài recipe cần xử lý thủ công.
- **ENV:** hỗ trợ profile STDIO (cả managed và external). Với package có ENV bắt buộc từ Registry, cài package và thêm profile trước, sau đó vào Kho MCP → Đã cài → ENV. Lưu từng biến, rồi kiểm tra và bật MCP. Tên biến có thể xem; giá trị không trả lại giao diện. Giá trị được bảo vệ bằng Windows DPAPI theo tài khoản hiện tại, lưu ở thư mục AppData/profile-env; không nằm trong settings.json hoặc gateway-servers.json. Không hỗ trợ ghi đè PATH và một số biến hệ thống. Không nhập token vào command/args. MCP được cấp ENV có thể đọc các giá trị của nó; DPAPI bảo vệ dữ liệu khi lưu, không phải sandbox. Nhật ký Gateway che các giá trị ENV đã cấu hình ở dạng literal/JSON-escaped, nhưng không bảo đảm lọc mọi dạng biến đổi hoặc mọi dữ liệu nhạy cảm mà MCP xuất ra.
- **Lịch sử:** giữ tối đa 200 mục cài đặt/chuyển phiên bản gần nhất để xem; phân loại lỗi thay vì ghi log thô hoặc ENV ra file. Nhật ký phiên hiện tại vẫn dùng để xem chi tiết.
- **Sao lưu:** xuất JSON schema 1, gồm recipe npm/PyPI, phiên bản và tên ENV. Mặc định không xuất args và profile cài ngoài; có thể chọn bao gồm command/args/URL sau khi xác nhận rủi ro (có thể chứa bí mật hoặc đường dẫn local). Không bao gồm giá trị ENV, OAuth/ngrok token, MCPB/DXT hoặc binary. Đọc file backup chỉ hiển thị các mục để xem/cài/lưu từng cái, không tự thực thi, bật hay ghi đè profile. Cấu hình đã chỉnh thủ công của managed profile cần đối chiếu lại trên máy đích. File đã tồn tại sẽ không bị ghi đè.
- **Runtime NPM:** kiểm tra engines bằng npm semver, có thể tải Node.js LTS tương thích vào managed-node/<version>, kiểm SHA256 và giữ Node hệ thống/Gateway cũ. Package chọn executable Node riêng, không chỉnh PATH hệ thống. Cần có Node.js/npm ban đầu để thực hiện kiểm tra.
- **Giới hạn:** chưa có cập nhật tự động, dọn runtime tự động, sandbox, phân quyền từng tool, cài GitHub/Docker tự động hoặc migration package đã cài bên ngoài. Hỗ trợ repair/update tự động chuẩn bị bản riêng cho npm/PyPI; bundle MCPB/DXT cần file mới và kiểm tra thủ công. Chưa hỗ trợ secret HTTP header hoặc MCPB user_config.

Kiểm thử phát triển trên Windows: `npm run build`, `cd src-tauri; cargo check --locked`, `cargo test --locked --lib`. Không cần dừng bản ứng dụng đang chạy để kiểm tra mã nguồn.

## Giới hạn thư mục theo profile (Folder Access)

- Trong **MCP Servers** hoặc **Kho MCP → Đã cài**, chọn **Giới hạn thư mục** của profile STDIO. Dừng Gateway/Tunnel trước khi thay đổi. Bật chế độ, chọn tối đa 32 thư mục tuyệt đối trên ổ đĩa Windows, chọn Chỉ đọc (mặc định) hoặc Đọc/ghi, lưu rồi kiểm tra và bật MCP lại.
- Endpoint giữ nguyên slug/URL nhưng sử dụng server file-only tích hợp, **không chạy Desktop Commander hay server gốc** khi chế độ giới hạn bật. Chế độ chỉ đọc cung cấp 4 tool; đọc/ghi cung cấp 6 tool. Nếu danh sách thư mục rỗng, vẫn có thể lưu: chế độ deny-all chỉ cung cấp `list_allowed_directories` và từ chối mọi thao tác file. Xóa quyền thư mục không xóa dữ liệu. Muốn khôi phục MCP gốc phải tắt giới hạn và xác nhận riêng. Đọc/ghi chỉ hỗ trợ văn bản UTF-8 tối đa 1 MiB, liệt kê sâu tối đa 3 cấp. Mặc định không có shell; không có tool URL, xóa, di chuyển, thay đổi config hoặc định dạng tài liệu chuyên biệt của Desktop Commander gốc. Có thể bật Terminal phê duyệt từng lệnh riêng (xem phần dưới).
- Kiểm tra đường dẫn tuyệt đối, canonical path, file handle, từ chối đường dẫn ngoài phạm vi, symlink/junction/reparse point, hard link của file, tên thiết bị và alternate data stream. Thư mục cấu hình và runtime của ứng dụng được bảo vệ. Chọn thư mục làm việc nhỏ nhất cần thiết; không chọn cả ổ hoặc thư mục chứa secret/script tự chạy.
- Đây là giới hạn ở tầng ứng dụng, không phải Windows sandbox; không bảo vệ tuyệt đối trước tiến trình local có cùng quyền đang thay đổi hệ thống file đồng thời. Chỉ áp dụng endpoint được cấu hình; các MCP khác và Desktop Commander chạy bên ngoài vẫn có quyền riêng. Không mở tunnel không có OAuth. Đọc/ghi có thể thay đổi nội dung file được phép, kể cả cấu hình dự án.
- Tắt giới hạn sẽ khôi phục server gốc (quyền có thể rộng hơn); cần xác nhận, profile chuyển về tắt. Không tự chuyển phiên bản package gốc khi đang dùng file-only. Backup JSON hiện bỏ qua profile đang giới hạn để tránh khôi phục thành endpoint không giới hạn; cấu hình lại quyền thư mục trên máy đích.
- Sau khi đổi chế độ, cập nhật/làm mới danh sách tool trong AI client. Kiểm thử bằng cargo test --locked --lib và script smoke với thư mục giả lập, không thay đổi cấu hình đang sử dụng.

## Xác nhận ngrok Authtoken (0.2.1)

- Vào Cài đặt → ngrok → Authtoken. Ứng dụng tự gọi `ngrok config check` và kiểm tra trường authtoken của YAML v2/v3; nhận biết cấu hình còn tồn tại sau khi cài lại. Nếu `NGROK_AUTHTOKEN` có giá trị trong môi trường Windows, nó được ưu tiên và giao diện không ghi đè file một cách gây hiểu nhầm.
- Dán Authtoken (có thể dán cả lệnh ngrok config add-authtoken đơn giản từ Dashboard), bấm Lưu. Chỉ xóa ô nhập khi lệnh lưu và việc đọc lại đúng token đã thành công. Giá trị token không hiện trong trạng thái hoặc log.
- "Đã lưu · chưa xác thực online" chỉ xác nhận cấu hình local. Bấm **Kiểm tra xác thực online** khi không chạy Tunnel. App tạo phiên agent tạm bằng ngrok start --none, với config riêng không có endpoint và web_addr: false; không mở tunnel, không ghi token vào file tạm và dừng tiến trình thử sau khi có kết quả/hết thời gian chờ. Kiểm tra này dùng credential hiệu lực, không kiểm tra domain/endpoint/OAuth thực tế. Nếu ngrok đạt giới hạn phiên agent đồng thời, kết quả có thể là blocked dù token đúng; không tự dừng agent khác.
- Khi Tunnel lỗi, Dashboard hiện mã ERR_NGROK và hướng dẫn, không ghi stdout/stderr thô vì có thể chứa credential. Xác thực ngrok thành công không đồng nghĩa ChatGPT OAuth/MCP đã hoạt động.
- Sau khi đổi token, kiểm tra lại domain cố định ngay bên dưới trong cùng khối ngrok ở Cài đặt. Mỗi máy nên dùng Authtoken riêng do tài khoản ngrok có quyền với domain đó cấp.
## Cấu hình ngrok & kiểm tra hạn mức

- Vào **Cài đặt → ngrok → Thêm cấu hình** để lưu tên, domain đã được cấp và Authtoken của một tài khoản hoặc workspace mà bạn có quyền sử dụng. App chỉ chạy một Tunnel tại một thời điểm; lựa chọn mặc định vẫn sử dụng cấu hình ngrok hệ thống hiện tại. Không tự xoay tài khoản, tự mở Tunnel hay tự bỏ OAuth khi đạt quota.
- Access Token (tùy chọn) dạng `ngrok_pat_…` được tạo ở ngrok Dashboard → Access Tokens, chỉ cần quyền `ngrok:limits:read` cho tài khoản tương ứng. Không dùng API Key hoặc Authtoken để đọc limits. Cả hai credential của cấu hình mới được mã hóa Windows DPAPI theo người dùng, trong `ngrok-profiles.dpapi` ở AppData. Không xuất credential qua snapshot/backup hoặc ghi token vào log; không ghi đè Authtoken hệ thống. DPAPI bảo vệ dữ liệu lúc lưu, không cô lập tiến trình chạy với cùng quyền người dùng.
- Bấm **Kiểm tra quota** để gọi tool chỉ đọc `platform_get_limits` tại MCP chính thức của ngrok (`https://mcp.ngrok.com/mcp`). Chỉ tính phần trăm khi nhận được cặp số sử dụng/hạn mức có tên metric phù hợp. Nếu API trả cấu trúc chưa hỗ trợ, xem dữ liệu limits dạng văn bản và Dashboard Usage; không coi dữ liệu thiếu là quota bằng 0. Thông tin thuộc tài khoản của Access Token; chưa tự đối chiếu quyền sở hữu domain hoặc Authtoken với Access Token. Hạn mức được trả về có thể là mức bao gồm của gói trả phí, không nhất thiết là mức ngừng phục vụ.
- Khi chạy Tunnel với cấu hình đã chọn và có Access Token, UI kiểm tra khoảng 5 phút/lần (khi ứng dụng còn hoạt động), cảnh báo khi vượt ngưỡng 70/85/95/100%. Dữ liệu cũ hơn 10 phút được đánh dấu. Không có kiểm tra toàn bộ tài khoản theo lịch để chuyển Tunnel; khi hết quota, xem Usage, nâng gói hoặc dùng nhà cung cấp khác.
- Dừng Tunnel trước khi chọn/sửa/xóa cấu hình. Chọn URL trong Cài đặt hoặc Tổng quan; xác nhận bảo mật rồi mở Tunnel. Khi dùng cấu hình đã lưu, OAuth bắt buộc bật. Thay domain cần kết nối lại các MCP trong ChatGPT. Không tự thu hồi phiên OAuth cũ; quản lý phiên tại Cài đặt. 
- Xem hướng dẫn chính thức tại https://ngrok.com/docs/mcp-server/tools và https://ngrok.com/docs/pricing-limits/free-plan-limits.

## Cloudflare Tunnel (remotely managed)

- **Cài đặt → Tunnel provider**: chọn ngrok hoặc Cloudflare khi Tunnel đã dừng. Cấu hình ngrok cũ và quota được giữ riêng. Không tự chuyển provider hoặc tự khởi động Tunnel.
- **Cloudflare**: dùng cloudflared có sẵn trong PATH hoặc thư mục portable. Trang Công cụ có tùy chọn cài từ release chính thức cloudflare/cloudflared trên GitHub, chỉ chấp nhận asset có SHA256 khớp metadata. Nếu không có checksum/gói tương thích, cài từ Cloudflare hoặc Winget: `winget install --id Cloudflare.cloudflared --exact`. Không cài service nền.
- Tạo một **Tunnel riêng dành cho MCP** trên Cloudflare Dashboard → Networking → Tunnels. Tạo Published application route với domain thuộc DNS zone bạn quản lý, Service HTTP `127.0.0.1:<OAuth port>` (mặc định 8001), Path trống, HTTP Host Header mặc định. Không trỏ thẳng port Gateway; không thêm route tới dịch vụ local khác trong Tunnel này.
- Nhập hostname và Tunnel Token vào app; bấm Lưu. Token được mã hóa bằng Windows DPAPI trong AppData `cloudflare.dpapi`; không trả token qua snapshot hoặc ghi log. Lệnh child nhận token qua biến môi trường TUNNEL_TOKEN, không truyền qua tham số dòng lệnh. DPAPI không bảo vệ trước tiến trình khác chạy với cùng quyền Windows. Không dùng Quick Tunnel.
- Chọn Cloudflare, chạy Gateway, đọc/xác nhận quyền public rồi Mở Tunnel. OAuth bắt buộc. App chỉ báo URL public khi truy cập được metadata của chính OAuth proxy vừa tạo và endpoint MCP trả 401 Bearer challenge đúng domain. Không gọi tool khi kiểm tra. Nếu route/DNS chưa đúng, không copy URL Cloudflare trong thẻ Kết nối ChatGPT. Connector do app mở sẽ dừng nếu phát hiện route không đúng OAuth hoặc nhiều lần không xác minh được. App không thể kiểm tra toàn bộ route từ xa bằng Tunnel Token; cần tạo tunnel riêng đúng hướng dẫn. Kiểm tra Access/WAF/cache nếu chúng cản trở luồng OAuth; giữ xác thực của app.
- Cấu hình DNS/route phải thực hiện trên Cloudflare Dashboard, vì Tunnel Token không phải API Token quản lý DNS. Khi đổi domain, kết nối lại MCP trong ChatGPT và xem lại phiên OAuth cũ. App quản lý connector do app khởi chạy, không dừng service/connector ngoài app.
- Tài liệu: https://developers.cloudflare.com/tunnel/get-started/ và https://developers.cloudflare.com/tunnel/reference/run-parameters/.

### Terminal yêu cầu phê duyệt (Windows)

Trong MCP Servers → Giới hạn thư mục, giữ giới hạn file, thêm ít nhất một thư mục, tắt Chỉ đọc, chọn **Hỏi trước mỗi lệnh**. Lưu quyền, kiểm tra và bật lại MCP, rồi chạy Gateway. Refresh/reconnect MCP client để nhận schema tool mới. Khi profile dùng Terminal được public, OAuth bắt buộc bật. Profile cũ mặc định tắt Terminal; cấu hình deny-all hoặc chỉ đọc không quảng cáo tool Terminal.

- `start_process`: command PowerShell, workdir tuyệt đối thuộc thư mục được phép, timeout_ms tùy chọn (mặc định 30 giây, tối đa 120 giây). Trả request_id ngay, không thực thi trước khi xác nhận trên máy Windows. Mỗi profile worker chỉ nhận một yêu cầu đang chờ/chạy, có cooldown 3 giây.
- Dialog trong cửa sổ chính của ứng dụng hiển thị toàn bộ lệnh, workdir và timeout, mặc định Từ chối; tự từ chối sau 60 giây hoặc khi ứng dụng không nhận được yêu cầu. Không có MCP tool duyệt hộ. Không gửi lệnh lại khi đang chờ; dùng `read_process_output` với request_id để đọc trạng thái và kết quả (giữ kết quả mới nhất trong tối đa 5 phút, stdout/stderr tối đa 64 KiB mỗi stream).
- Đây là chế độ một lệnh PowerShell không tương tác, chưa có REPL, nhập stdin, phiên dev server lâu dài hoặc sandbox. Windows Job Object quản lý tiến trình con thông thường; không cô lập file, mạng, quyền Windows hay tác vụ qua dịch vụ khác. Lệnh đã duyệt có thể truy cập ngoài thư mục đã chọn. Hãy kiểm tra cả nội dung script mà lệnh gọi. Không tự tăng quyền hệ thống.
- Nhật ký chỉ ghi ID và trạng thái yêu cầu, không chủ động ghi nguyên văn lệnh hoặc output; không coi toàn bộ log của gateway bên thứ ba là đã được loại bỏ mọi thông tin nhạy cảm. Dừng Gateway để hủy phiên scoped MCP. Giữ OAuth và bảo vệ máy Windows. Trước khi hạ về phiên bản cũ không hiểu trường terminalApproval, tắt Terminal và lưu quyền trên phiên bản mới.

### Popup thống nhất trong ứng dụng

- UI Tauri/React dùng Dialog chung cho xác nhận xóa MCP/cấu hình ngrok, quyền thư mục, ENV, OAuth, cài/gỡ/chuyển phiên bản package và xuất backup. Đóng, Hủy hoặc Escape không đồng ý thao tác. Lỗi sao chép dùng toast, không hiển thị token trong popup. File picker và Save As vẫn dùng hộp chọn file/thư mục của hệ điều hành.
- Yêu cầu Terminal xuất hiện trong cửa sổ chính, không dùng TaskDialog/MessageBox riêng. Kênh yêu cầu cục bộ chỉ bind loopback, có capability ngẫu nhiên theo profile và mỗi lần chạy Gateway; capability được truyền cho scoped worker qua cấu hình runtime đã được bảo vệ, không phải token phê duyệt và không trả qua MCP. Chỉ main webview có lệnh quyết định; TCP nhận đề xuất chứ không nhận quyết định. App hiển thị từng yêu cầu, OAuth được ưu tiên, yêu cầu hết hạn mặc định từ chối. Khi Gateway dừng, kênh bị đóng. Không ghi lệnh vào event/log của kênh này. Cơ chế này không cô lập các tiến trình local có cùng quyền Windows.
- Không tự cấp quyền Terminal hoặc bỏ bước phê duyệt. Cần build/kiểm thử Windows sau khi thay mã nguồn để xác nhận việc truyền ENV của Supergateway và luồng phê duyệt thực tế; bản cũ đang chạy không tự nhận backend mới nếu không dùng chế độ dev có reload.

### Kiểm tra Cloudflare trước khi thiết lập route
- Dùng Tunnel riêng mới tạo chỉ cho MCP, chưa có route tới dịch vụ khác. Dừng Gateway và Tunnel, chọn Cloudflare, lưu Tunnel Token và hostname. Bấm **Kiểm tra kết nối** và xác nhận. App khởi chạy connector riêng, không khởi động Gateway/OAuth Proxy; không cài Windows Service.
- App đọc `/ready` trên metrics port loopback riêng của connector để xác nhận ít nhất một kết nối Edge. Khi hiện **Edge đã kết nối**, bấm Continue trên Cloudflare Dashboard và tạo Published application route: hostname đã lưu, HTTP `127.0.0.1:<OAuth port>` (mặc định 8001), Path trống.
- Bấm **Dừng thiết lập** sau khi tạo route; rồi Chạy Gateway và Mở Tunnel. Khi chạy Tunnel chính thức, kiểm tra HTTPS và OAuth vẫn bắt buộc trước khi công bố URL MCP. Không coi kết nối Edge là đã xác minh route.
- Kiểm tra tự dừng nếu chưa xác thực được sau 90 giây hoặc đạt 10 phút tổng cộng. Trong thời gian thiết lập, không cho đổi nhà cung cấp, sửa cấu hình hoặc chạy Gateway. Không tự kiểm tra sau khi lưu token. Không truy xuất/hiển thị token hay log thô. Tunnel Token không cho app kiểm tra trước toàn bộ cấu hình route từ xa; người dùng phải đảm bảo Tunnel chỉ dành cho MCP.
