import SwiftUI

struct Header: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("PERSONAL")
                .font(.caption)
                .bold()
                .foregroundStyle(.secondary)
            Text("Your team")
                .font(.largeTitle)
                .bold()
            Text("3 desks connected")
                .font(.subheadline)
                .foregroundStyle(.secondary)
            Divider()
            HStack(spacing: 12) {
                Text("Jane")
                    .font(.headline)
                Spacer()
                Text("Powerhouse")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
            Divider()
        }
        .padding(8)
    }
}
